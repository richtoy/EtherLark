//! SENSOR mode: weather stations and tyre pressure sensors around 433.92, 868.3 and 315 MHz. Receive only.
//!
//! ```text
//! engine thread: IQ ──▶ radio (find signals, cut them into pulses) ──▶ bits ──▶ weather + tyres ──▶ best ──▶ one entry per sensor
//!            UI ◀──────────────────── SensorStatus when something changed ◀────────────────────────────────────┘
//! ```
//!
//! Every 0.4 s the last second is looked at as a whole. Rounds overlap, so that a message is complete in at
//! least one of them.
//!
//! **Which sensor is it?** Every decoder gets every signal. Each result says how many bits had to be right
//! (checksum, fixed bits); the one with the most wins, and the others are shown behind it.
//!
//! **Privacy.** Tyre sensors send a number that never changes, so it can tell that a certain car
//! passed by. Numbers stay in memory: nothing here writes them to a file or the log, and a tyre sensor
//! is forgotten ten minutes after it was last heard. Tests use invented numbers only; keep real ones out of the
//! repository.

pub mod bits;
pub mod radio;
pub mod tyres;
pub mod weather;
pub mod weather_fsk;

use crate::dsp::C32;
use crate::dsp::resampler::Channelizer;
use bits::{Package, Slice};
use radio::Train;

/// Seconds looked at in one round, and between rounds.
const WINDOW: f64 = 1.1;
const STEP: f64 = 0.4;
/// The band that is watched: this far to either side, Hz.
pub const REACH: f64 = 1_000_000.0;
/// Faster sources are brought down to this rate first.
const BAND_RATE: f64 = 2_400_000.0;
/// A message this long after the one before is a new transmission, seconds.
const PAUSE: f64 = 1.0;
/// Tyre sensors are forgotten after this time, seconds.
const FORGET: f64 = 600.0;
/// Fewer right bits than this, and the message has to come twice.
const TRUST: u8 = 12;
/// Two points for every look with a signal, one off for every look without: from here on it is steady. That is
/// about 6 seconds.
const STEADY: u32 = 30;
/// Sensors kept.
const KEEP: usize = 500;

/// Usual frequencies: name, frequency, what is there.
pub const CHANNELS: [(&str, u64, &str); 3] = [
    ("433", 433_920_000, "most weather stations and tyre sensors in Europe"),
    ("868", 868_300_000, "newer weather stations in Europe (Bresser, Ecowitt, LaCrosse, TFA, Davis)"),
    ("315", 315_000_000, "tyre sensors in America and Japan"),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Weather,
    Tyre,
}

/// A type of sensor.
pub struct Device {
    pub name: &'static str,
    /// where it is found
    pub used: &'static str,
    pub kind: Kind,
    pub fsk: bool,
    pub slice: Slice,
    pub read: fn(&Package) -> Option<Reading>,
}

/// What one message says. Everything is optional: no sensor measures it all.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Reading {
    /// a more exact name, when the contents tell
    pub name: Option<&'static str>,
    /// Tyre sensors keep theirs for life; weather sensors choose a new one with new batteries.
    pub id: Option<u64>,
    /// position of a switch, for more than one sensor
    pub channel: Option<u8>,
    /// °C
    pub temperature: Option<f32>,
    /// %
    pub humidity: Option<f32>,
    /// average wind and gusts, m/s
    pub wind: Option<f32>,
    pub gust: Option<f32>,
    /// where the wind comes from, degrees
    pub direction: Option<f32>,
    /// since the battery was put in, mm
    pub rain: Option<f32>,
    pub air_hpa: Option<f32>,
    pub uv: Option<f32>,
    pub lux: Option<f32>,
    /// above the air around, kPa
    pub tyre_kpa: Option<f32>,
    pub battery_low: Option<bool>,
    pub note: String,
    /// how many bits had to be right by chance for this to be wrong
    pub check: u8,
}

impl Reading {
    /// The measured values as text: what, and how much. The same everywhere, so that window and command line agree.
    pub fn values(&self) -> Vec<(&'static str, String)> {
        let mut v = Vec::new();
        let mut add = |what, x: Option<String>| v.extend(x.map(|x| (what, x)));
        // bar as on a pump
        add("pressure", self.tyre_kpa.map(|x| format!("{:.2} bar", x / 100.0)));
        add("temperature", self.temperature.map(|x| format!("{x:.1} °C")));
        add("humidity", self.humidity.map(|x| format!("{x:.0} %")));
        add("wind", self.wind.map(|x| format!("{x:.1} m/s")));
        add("gusts", self.gust.map(|x| format!("{x:.1} m/s")));
        add("from", self.direction.map(|x| format!("{} ({x:.0}°)", compass(x))));
        add("rain counter", self.rain.map(|x| format!("{x:.1} mm")));
        add("air pressure", self.air_hpa.map(|x| format!("{x:.0} hPa")));
        add("UV index", self.uv.map(|x| format!("{x:.1}")));
        add("light", self.lux.map(|x| format!("{x:.0} lux")));
        v
    }
    /// Takes over what the other one says and this one doesn't: some sensors send their values in turns.
    fn fill(&mut self, old: &Reading) {
        macro_rules! keep { ($($f:ident),*) => { $( if self.$f.is_none() { self.$f = old.$f; } )* } }
        keep!(temperature, humidity, wind, gust, direction, rain, air_hpa, uv, lux, tyre_kpa, battery_low);
    }
}

/// The nearest of sixteen directions
fn compass(degrees: f32) -> &'static str {
    const NAMES: [&str; 16] = ["N", "NNE", "NE", "ENE", "E", "ESE", "SE", "SSE", "S", "SSW", "SW", "WSW", "W", "WNW", "NW", "NNW"];
    NAMES[(degrees / 22.5).round() as usize % 16]
}

/// A sensor with its latest values.
#[derive(Clone, Debug)]
pub struct Sensor {
    pub name: &'static str,
    pub used: &'static str,
    pub kind: Kind,
    pub reading: Reading,
    /// other types that fit as well
    pub also: Vec<&'static str>,
    pub freq_hz: f64,
    pub level_db: f32,
    pub fsk: bool,
    /// transmissions heard (repeats count once)
    pub heard: u32,
    /// seconds of signal when it was last heard
    pub last: f64,
    /// time of day it was last heard
    pub clock: String,
}

/// Engine → UI snapshot.
#[derive(Clone, Debug, Default)]
pub struct SensorStatus {
    pub serial: u64,
    /// last heard first
    pub sensors: Vec<Sensor>,
    pub received: u64,
    pub now: f64,
    /// signals in the last round, Hz
    pub signals: Vec<f64>,
}

/// A message found in a pulse train.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
    pub name: &'static str,
    pub used: &'static str,
    pub kind: Kind,
    pub reading: Reading,
    pub at: f64,
    pub also: Vec<&'static str>,
}

/// All messages in a pulse train, the best one for each moment.
pub fn decode(t: &Train) -> Vec<Hit> {
    let mut hits: Vec<Hit> = Vec::new();
    let mut cuts: Vec<(Slice, Vec<Package>)> = Vec::new();
    for d in tyres::DEVICES.iter().chain(weather::DEVICES).chain(weather_fsk::DEVICES).filter(|d| d.fsk == t.fsk) {
        // several types share one way to cut
        let n = cuts.iter().position(|c| c.0 == d.slice).unwrap_or_else(|| {
            cuts.push((d.slice, d.slice.cut(&t.pulses)));
            cuts.len() - 1
        });
        for p in &cuts[n].1 {
            if let Some(reading) = (d.read)(p) {
                hits.push(Hit { name: reading.name.unwrap_or(d.name), used: d.used, kind: d.kind, reading, at: p.at, also: Vec::new() });
            }
        }
    }
    best(hits)
}

/// Of the messages at one moment, keeps the one with the best checksum.
fn best(mut hits: Vec<Hit>) -> Vec<Hit> {
    hits.sort_by(|a, b| b.reading.check.cmp(&a.reading.check));
    let mut out: Vec<Hit> = Vec::new();
    for h in hits {
        match out.iter_mut().find(|o| (o.at - h.at).abs() < 0.15) {
            // A long checksum leaves no doubt.
            Some(o) if o.name != h.name && o.reading.check < 20 && !o.also.contains(&h.name) => o.also.push(h.name),
            Some(_) => {}
            None => out.push(h),
        }
    }
    out
}

/// The whole decoder. Owned by the engine thread while the mode is on.
#[derive(Default)]
pub struct Receiver {
    rate: f64,
    front: Option<Channelizer>,
    band: Vec<C32>,
    /// samples before `band[0]`
    before: u64,
    new: usize,
    freq: f64,
    status: SensorStatus,
    /// Frequencies with a signal, and how often lately
    often: Vec<(f64, u32)>,
    /// Heard once, with a weak checksum: shown when it comes again.
    doubtful: Vec<(Sensor, f64)>,
    published: f64,
}

impl Receiver {
    /// Decodes a block of the band. `offset` is where `freq` lies in it, Hz.
    pub fn process(&mut self, iq: &[C32], rate: f64, freq: f64, offset: f64) -> Option<SensorStatus> {
        if self.freq != freq || self.rate == 0.0 {
            // other frequency: old samples have nothing to do with the new ones
            self.freq = freq;
            self.front = (rate > BAND_RATE || offset != 0.0).then(|| Channelizer::new(rate, rate.min(BAND_RATE), REACH.min(rate * 0.45)));
            self.rate = rate.min(BAND_RATE);
            self.band.clear();
            self.often.clear();
        }
        let old = self.band.len();
        match &mut self.front {
            Some(f) => {
                f.set_offset(offset);
                f.process(iq, &mut self.band);
            }
            None => self.band.extend_from_slice(iq),
        }
        self.new += self.band.len() - old;
        if (self.new as f64) < STEP * self.rate {
            return None;
        }
        self.new = 0;
        self.look()
    }

    /// Looks at the last second.
    pub fn look(&mut self) -> Option<SensorStatus> {
        let extra = self.band.len().saturating_sub((WINDOW * self.rate) as usize);
        self.band.drain(..extra);
        self.before += extra as u64;
        let start = self.before as f64 / self.rate;
        let now = start + self.band.len() as f64 / self.rate;
        self.status.now = now;
        let trains = radio::trains(&self.band, self.rate, REACH.min(self.rate * 0.45), start, &self.steady());
        self.count(&trains);
        self.status.signals.clear();
        let mut news = false;
        let mut hits = Vec::new();
        for t in &trains {
            if !t.fsk && !self.status.signals.iter().any(|f| *f == self.freq + t.freq) {
                self.status.signals.push(self.freq + t.freq);
            }
            hits.extend(decode(t).into_iter().map(|h| (h, t)));
        }
        // the same message from another speed, polarity or neighbouring frequency
        hits.sort_by(|a, b| b.0.reading.check.cmp(&a.0.reading.check).then(b.1.level_db.total_cmp(&a.1.level_db)));
        let mut done: Vec<(Kind, f64)> = Vec::new();
        for (h, t) in hits {
            if done.iter().any(|d| (d.1 - h.at).abs() < 0.05) {
                continue;
            }
            done.push((h.kind, h.at));
            news |= self.add(h, t);
        }
        let old = self.status.sensors.len();
        self.status.sensors.retain(|s| s.kind != Kind::Tyre || now - s.last < FORGET);
        self.doubtful.retain(|d| now - d.1 < 300.0);
        news |= old != self.status.sensors.len();
        if !news && now - self.published < 0.5 {
            return None;
        }
        self.published = now;
        self.status.serial += 1;
        Some(self.status.clone())
    }

    /// Signals seen in every look for some seconds. No sensor sends that long.
    fn steady(&self) -> Vec<f64> {
        self.often.iter().filter(|o| o.1 >= STEADY).map(|o| o.0).collect()
    }
    fn count(&mut self, trains: &[Train]) {
        for o in &mut self.often {
            let seen = trains.iter().any(|t| !t.fsk && (t.freq - o.0).abs() < radio::SAME);
            // Steady ones aren't all looked at in every round, so they are forgotten slowly.
            o.1 = if seen { (o.1 + 2).min(4 * STEADY) } else { o.1.saturating_sub(1) };
        }
        self.often.retain(|o| o.1 > 0);
        for t in trains.iter().filter(|t| !t.fsk) {
            if !self.often.iter().any(|o| (t.freq - o.0).abs() < radio::SAME) {
                self.often.push((t.freq, 2));
            }
        }
    }

    /// Brings the list up to date. Returns true if it changed.
    fn add(&mut self, h: Hit, t: &Train) -> bool {
        let same = |s: &Sensor| s.name == h.name && s.reading.id == h.reading.id && s.reading.channel == h.reading.channel;
        let clock = || chrono::Local::now().format("%H:%M:%S").to_string();
        let list = &mut self.status.sensors;
        if let Some(k) = list.iter().position(same) {
            let s = &mut list[k];
            if h.at <= s.last + 0.003 {
                return false;
            }
            if h.at > s.last + PAUSE {
                s.heard += 1;
                self.status.received += 1;
            }
            s.last = h.at;
            s.clock = clock();
            s.level_db = t.level_db;
            s.freq_hz = self.freq + t.freq;
            let old = std::mem::replace(&mut s.reading, h.reading);
            s.reading.fill(&old);
            let s = list.remove(k);
            list.insert(0, s);
            return true;
        }
        let s = Sensor {
            name: h.name,
            used: h.used,
            kind: h.kind,
            also: h.also,
            freq_hz: self.freq + t.freq,
            level_db: t.level_db,
            fsk: t.fsk,
            heard: 1,
            last: h.at,
            clock: clock(),
            reading: h.reading,
        };
        if s.reading.check < TRUST {
            let known = self.doubtful.iter().position(|d| d.0.name == s.name && d.0.reading.id == s.reading.id && d.0.reading.channel == s.reading.channel);
            match known {
                Some(k) if s.last > self.doubtful[k].1 + 0.003 => {
                    self.doubtful.remove(k);
                }
                Some(_) => return false,
                None => {
                    let at = s.last;
                    self.doubtful.push((s, at));
                    return false;
                }
            }
        }
        self.status.received += 1;
        self.status.sensors.insert(0, s);
        self.status.sensors.truncate(KEEP);
        true
    }
}

#[cfg(test)]
mod tests;
