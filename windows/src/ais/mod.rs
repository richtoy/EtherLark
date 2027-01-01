//! AIS mode: ships on 162 MHz, with the stations, buoys and emergency beacons that use the same
//! system.
//!
//! ```text
//!                 ┌▶ channel A, 161.975 MHz ─▶ demod ─┐
//! engine: IQ ─────┤                                   ├▶ message ─▶ Tracker (one entry per sender)
//!                 └▶ channel B, 162.025 MHz ─▶ demod ─┘                 │
//!                                       UI ◀── AisStatus twice a second ◀┘
//! ```
//!
//! * [`demod`] finds the transmissions and reads their bits, [`message`] knows what they say,
//!   [`country`] which country a number belongs to. [`example`] is a transmitter for tests.
//! * Every sender uses both channels in turn, so one channel alone would show the same ships, only
//!   half as often.
//!
//! Times are seconds of received signal, not the clock, so a recording gives the same result as
//! the live signal.

pub mod country;
pub mod demod;
pub mod example;
pub mod message;

use crate::adsb::cpr::distance_bearing;
use crate::dsp::C32;
use crate::dsp::resampler::Channelizer;
use demod::Burst;
use message::{Kind, Report};
use std::collections::{BTreeMap, HashMap, VecDeque};

/// The middle between both channels: this is what the receiver is tuned to.
pub const FREQ: u64 = 162_000_000;
/// Name and distance from [`FREQ`], Hz
pub const CHANNELS: [(char, f64); 2] = [('A', -25_000.0), ('B', 25_000.0)];
/// What has to fit in the received band, to either side of [`FREQ`], Hz
pub const HALF_BAND: f64 = 37_500.0;
/// Bandwidth of a channel to either side of its middle that is kept, Hz
pub const PASS: f64 = 11_000.0;
/// A sender leaves the list this long after its last message. Ships at anchor speak every 3
/// minutes, so some messages may get lost before.
const FORGET_S: f64 = 1200.0;
/// A position older than this says nothing about how far a ship can have come.
const POSITION_S: f64 = 600.0;
/// Texts kept, newest first
const TEXTS: usize = 50;

/// A ship or another sender: everything it said, put together from several messages.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Station {
    pub mmsi: u32,
    pub kind: Kind,
    /// the newest value of everything; `number` is the last message's type
    pub said: Report,
    pub position_at: f64,
    /// earlier positions, oldest first
    pub trail: Vec<(f64, f64)>,
    pub messages: u64,
    pub level_db: f32,
    /// of its transmitter and of this receiver together, Hz
    pub offset_hz: f32,
    pub last: f64,
    /// positions in a row that didn't fit the last one
    misfits: u32,
}

impl Station {
    pub fn is_emergency(&self) -> bool {
        // (a beacon that is being tested says 15 instead)
        self.said.status == Some(14)
    }
    /// The name it sent, or its number.
    pub fn title(&self) -> String {
        self.said.name.clone().unwrap_or_else(|| format!("{:09}", self.mmsi))
    }
    pub fn length_m(&self) -> Option<u16> {
        self.said.size.map(|s| s[0] + s[1]).filter(|l| *l > 0)
    }
    pub fn width_m(&self) -> Option<u16> {
        self.said.size.map(|s| s[2] + s[3]).filter(|l| *l > 0)
    }
    /// Does it move? Otherwise its course is only noise.
    pub fn moves(&self) -> bool {
        self.said.speed_kt.is_some_and(|v| v >= 0.5)
    }
    /// Where the symbol on the map points.
    pub fn direction(&self) -> Option<f32> {
        self.said.heading.or(self.said.course.filter(|_| self.moves()))
    }

    fn update(&mut self, r: Report, b: &Burst, now: f64) {
        self.messages += 1;
        self.last = now;
        let k = if self.messages == 1 { 1.0 } else { 0.2 };
        self.level_db += k * (b.level_db - self.level_db);
        self.offset_hz += k * (b.offset_hz - self.offset_hz);
        if let Some(k) = r.kind {
            self.kind = k;
        }
        if let Some(p) = r.place {
            self.place(p, now);
        }
        let s = &mut self.said;
        // only some messages tell these, and then a None says that it isn't known any more
        if matches!(r.number, 1..=3 | 9 | 18 | 19 | 27) {
            (s.speed_kt, s.course, s.heading, s.turn) = (r.speed_kt, r.course, r.heading, r.turn);
            s.exact = r.exact;
        }
        if matches!(r.number, 1..=3 | 27) {
            s.status = r.status;
        }
        if r.number == 21 {
            (s.adrift, s.only_virtual) = (r.adrift, r.only_virtual);
        }
        s.number = r.number;
        macro_rules! take {
            ($($f:ident),*) => { $(if r.$f.is_some() { s.$f = r.$f; })* };
        }
        take!(alt_m, name, callsign, imo, ship_type, size, draught_m, destination, eta, mark, text, clock);
    }

    fn place(&mut self, p: (f64, f64), now: f64) {
        if let Some(old) = self.said.place.filter(|_| now - self.position_at < POSITION_S) {
            // nothing afloat does more than 100 m a second; rescue aircraft do
            let fastest = if self.kind == Kind::Aircraft { 0.3 } else { 0.1 };
            if distance_bearing(old, p).0 > 1.0 + fastest * (now - self.position_at) {
                self.misfits += 1;
                if self.misfits <= 3 {
                    return;
                }
                // the old position was the wrong one: start again
                self.trail.clear();
            }
        }
        self.misfits = 0;
        self.said.place = Some(p);
        self.position_at = now;
        // a point every 50 m is enough to draw, and keeps the unrest of a ship at anchor out
        if self.trail.last().is_none_or(|&l| distance_bearing(l, p).0 > 0.05) {
            self.trail.push(p);
            if self.trail.len() > 2000 {
                self.trail.drain(..500);
            }
        }
    }
}

/// A text that somebody sent to everybody.
#[derive(Clone, Debug, PartialEq)]
pub struct Text {
    pub at: f64,
    pub mmsi: u32,
    pub text: String,
}

/// Engine → UI snapshot.
#[derive(Clone, Debug, Default)]
pub struct AisStatus {
    pub serial: u64,
    /// both channels are inside the received band
    pub in_band: bool,
    /// signal time, for "seen … ago"
    pub now: f64,
    /// by number
    pub stations: Vec<Station>,
    pub messages: u64,
    /// messages in the last minute
    pub per_minute: f32,
    /// messages on channel A and B
    pub channels: [u64; 2],
    pub noise_db: f32,
    /// messages by kind
    pub kinds: BTreeMap<&'static str, u64>,
    /// newest first
    pub texts: VecDeque<Text>,
}

impl AisStatus {
    /// How far the receiver is off, in millionths, if enough senders show it: each of them is off by
    /// a little, but not all in the same direction.
    pub fn tuning_error_ppm(&self) -> Option<f32> {
        let mut all: Vec<f32> = self.stations.iter().map(|s| s.offset_hz).collect();
        all.sort_by(f32::total_cmp);
        (all.len() >= 3).then(|| all[all.len() / 2] / (FREQ as f32 / 1e6))
    }
}

/// One channel's way from the received band to its messages.
struct Lane {
    tuner: Channelizer,
    signal: Vec<C32>,
    demod: demod::Channel,
    found: Vec<Burst>,
}

/// The whole decoder. Owned by the engine thread while the mode is on.
pub struct Receiver {
    rate: u32,
    center: f64,
    lanes: [Lane; 2],
    tracker: Tracker,
    published: f64,
    /// power of the last pieces of channel A, for the noise
    powers: VecDeque<f32>,
    serial: u64,
    /// Collect every accepted message in `list` as "!AIVDM" sentences (for the command line).
    pub keep_messages: bool,
    pub list: Vec<String>,
}

impl Receiver {
    /// For a signal of `rate` samples a second whose middle is at `center` Hz.
    pub fn new(rate: u32, center: f64) -> Self {
        let lanes = CHANNELS.map(|(_, offset)| {
            let mut tuner = Channelizer::new(rate as f64, demod::RATE, PASS);
            tuner.set_offset(FREQ as f64 + offset - center);
            Lane { tuner, signal: Vec::new(), demod: Default::default(), found: Vec::new() }
        });
        Self {
            rate,
            center,
            lanes,
            tracker: Default::default(),
            published: 0.0,
            powers: Default::default(),
            serial: 0,
            keep_messages: false,
            list: Vec::new(),
        }
    }

    pub fn fits(&self, rate: u32, center: f64) -> bool {
        self.rate == rate && self.center == center
    }

    /// Are both channels in a band of this rate and middle?
    pub fn in_band(rate: f64, center: f64) -> bool {
        (FREQ as f64 - center).abs() + HALF_BAND < rate / 2.0
    }

    /// Decodes a block of IQ. Returns a snapshot when it is time for one.
    pub fn process(&mut self, iq: &[C32]) -> Option<AisStatus> {
        for l in &mut self.lanes {
            l.signal.clear();
            l.tuner.process(iq, &mut l.signal);
            l.demod.process(&l.signal, &mut l.found);
        }
        for p in self.lanes[0].signal.chunks(480).filter(|p| p.len() == 480) {
            self.powers.push_back(p.iter().map(|v| v.norm_sqr()).sum::<f32>() / 480.0);
        }
        self.powers.drain(..self.powers.len().saturating_sub(1000));
        self.tracker.now += iq.len() as f64 / self.rate as f64;
        let mut found: Vec<(usize, Burst)> = (self.lanes.iter_mut().enumerate()).flat_map(|(i, l)| l.found.drain(..).map(move |b| (i, b))).collect();
        found.sort_by(|a, b| a.1.at.total_cmp(&b.1.at));
        for (i, b) in found {
            if self.tracker.accept(i, &b) && self.keep_messages {
                self.list.extend(message::sentences(&b.bytes, CHANNELS[i].0, self.tracker.messages as u32));
            }
        }
        if self.tracker.now - self.published < 0.5 {
            return None;
        }
        self.published = self.tracker.now;
        self.tracker.forget();
        Some(self.status())
    }

    pub fn status(&mut self) -> AisStatus {
        self.serial += 1;
        let t = &self.tracker;
        let mut stations: Vec<Station> = t.stations.values().filter(|s| s.is_sure()).cloned().collect();
        stations.sort_by_key(|s| s.mmsi);
        // the quietest pieces of 10 ms are the noise
        let mut quiet: Vec<f32> = self.powers.iter().copied().collect();
        quiet.sort_by(f32::total_cmp);
        let noise = quiet.get(quiet.len() / 10).copied().unwrap_or(0.0);
        AisStatus {
            serial: self.serial,
            in_band: true,
            now: t.now,
            stations,
            messages: t.messages,
            per_minute: t.recent.len() as f32 * 60.0 / t.now.clamp(5.0, 60.0) as f32,
            channels: t.channels,
            noise_db: 10.0 * noise.max(1e-15).log10(),
            kinds: t.kinds.clone(),
            texts: t.texts.clone(),
        }
    }
}

impl Station {
    /// The checksum has only 16 bits, so once in a long while noise becomes a message. One from a
    /// country that doesn't exist has to come twice.
    fn is_sure(&self) -> bool {
        self.messages > 1 || !country::country(self.mmsi).is_empty() || self.is_emergency()
    }
}

/// The list of senders.
#[derive(Default)]
struct Tracker {
    stations: HashMap<u32, Station>,
    now: f64,
    messages: u64,
    channels: [u64; 2],
    kinds: BTreeMap<&'static str, u64>,
    /// moments of the messages of the last minute
    recent: VecDeque<f64>,
    texts: VecDeque<Text>,
}

impl Tracker {
    fn accept(&mut self, channel: usize, b: &Burst) -> bool {
        let Some(r) = message::decode(&b.bytes) else { return false };
        let now = b.at / demod::RATE;
        self.messages += 1;
        self.channels[channel] += 1;
        *self.kinds.entry(message::title(r.number)).or_default() += 1;
        self.recent.push_back(now);
        if let Some(text) = &r.text {
            // repeated every few minutes: one line is enough
            self.texts.retain(|t| (t.mmsi, &t.text) != (r.mmsi, text));
            self.texts.push_front(Text { at: now, mmsi: r.mmsi, text: text.clone() });
            self.texts.truncate(TEXTS);
        }
        let s = self.stations.entry(r.mmsi).or_insert_with(|| Station { mmsi: r.mmsi, ..Default::default() });
        s.update(r, b, now);
        true
    }

    fn forget(&mut self) {
        let now = self.now;
        self.stations.retain(|_, s| now - s.last < FORGET_S);
        while self.recent.front().is_some_and(|t| now - t > 60.0) {
            self.recent.pop_front();
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::example::*;
    use super::*;
    use crate::explain::noise::{Rng, noise};

    /// Adds a message to a signal around [`FREQ`].
    pub fn send(iq: &mut [C32], rate: f64, channel: usize, at: f64, message: &[u8], amplitude: f64, offset: f64) {
        modulate(iq, rate, at, &transmission(message), CHANNELS[channel].1 + offset, amplitude);
    }

    #[test]
    fn follows_ships_on_both_channels() {
        let rate = 1_024_000.0;
        let mut iq = noise((rate * 4.0) as usize, 0.01, &mut Rng(3));
        let p = |k: i32| Some((52.0 + k as f64 * 0.001, 4.0 + k as f64 * 0.002));
        for k in 0..10 {
            let m = position(1, 244_000_001, 0, p(k), 12.0, 51.0, 50, None);
            send(&mut iq, rate, k as usize % 2, 0.1 + 0.3 * k as f64, &m, 0.05, 300.0);
        }
        send(&mut iq, rate, 0, 0.2, &voyage(244_000_001, "PTEST", "ETHER BREEZE", 70, (120, 18), 6.5, "ROTTERDAM"), 0.05, 300.0);
        // at the same moment as another one, on the other channel
        send(&mut iq, rate, 1, 0.1, &position(1, 970_011_111, 14, p(3), 0.5, 10.0, 511, None), 0.05, -200.0);
        // nonsense: far away for one message, and a country that doesn't exist
        send(&mut iq, rate, 1, 1.15, &position(1, 244_000_001, 0, Some((10.0, 10.0)), 12.0, 51.0, 50, None), 0.05, 300.0);
        send(&mut iq, rate, 1, 1.45, &position(1, 299_000_001, 0, p(5), 12.0, 51.0, 50, None), 0.05, 0.0);
        send(&mut iq, rate, 0, 3.3, &Writer::new(14, 2_442_000).put(0, 2).text("GALE WARNING", 12).bytes(112), 0.05, 0.0);

        let mut r = Receiver::new(rate as u32, FREQ as f64);
        r.keep_messages = true;
        let mut last = None;
        for b in iq.chunks(51_200) {
            last = r.process(b).or(last);
        }
        let s = r.status();
        assert!(last.is_some());
        assert_eq!((s.messages, s.stations.len(), r.list.len()), (15, 3, 16));
        let a = s.stations.iter().find(|a| a.mmsi == 244_000_001).unwrap();
        assert_eq!((a.title().as_str(), a.length_m(), a.width_m(), a.direction()), ("ETHER BREEZE", Some(120), Some(18), Some(50.0)));
        assert_eq!((a.said.status, a.said.destination.as_deref(), a.messages), (Some(0), Some("ROTTERDAM"), 12));
        assert!(distance_bearing(a.said.place.unwrap(), p(9).unwrap()).0 < 0.01);
        assert_eq!(a.trail.len(), 10);
        assert!((a.offset_hz - 300.0).abs() < 60.0, "{}", a.offset_hz);
        let sos = s.stations.iter().find(|a| a.kind == Kind::Distress).unwrap();
        assert!(sos.is_emergency() && !a.is_emergency());
        assert_eq!(s.texts[0].text, "GALE WARNING");
        assert!(s.channels[0] > 4 && s.channels[1] > 4);
    }

    /// Two minutes of noise on a channel must not become a ship.
    #[test]
    fn noise_gives_nothing() {
        let mut rng = Rng(21);
        let (mut c, mut out) = (demod::Channel::default(), Vec::new());
        for _ in 0..120 {
            c.process(&noise(48_000, 0.1, &mut rng), &mut out);
        }
        println!("{} places looked at closely, {} checksums that fit", c.tried, out.len());
        assert!(out.iter().all(|b| message::decode(&b.bytes).is_none()));
        assert!(c.tried < 120 * 20, "{}", c.tried);
    }

    /// Writes 24 s of invented ships off an invented coast, for screenshots and demonstrations:
    /// `AIS_DEMO=dir cargo test ais_demo -- --ignored`
    #[test]
    #[ignore]
    fn ais_demo() {
        let dir = std::env::var("AIS_DEMO").unwrap();
        let rate = 1_024_000.0;
        let mut rng = Rng(42);
        let mut iq = noise((rate * 24.0) as usize, 0.03, &mut rng);
        // number, name, type, length, width, status, lat, lon, knots, course, destination
        #[rustfmt::skip]
        let fleet: [(u32, &str, u32, u32, u32, u32, f64, f64, f32, f32, &str); 10] = [
            (244_000_101, "DEMO MERCHANT", 70, 190, 30, 0, 52.52, 4.30, 13.5, 32.0, "HAMBURG"),
            (636_000_102, "DEMO TANKER", 80, 250, 44, 1, 52.47, 4.38, 0.1, 210.0, "IJMUIDEN ANCH"),
            (219_000_103, "DEMO FERRY", 60, 160, 28, 0, 52.44, 4.48, 18.2, 285.0, "NEWCASTLE"),
            (244_000_104, "DEMO TUG", 52, 32, 10, 0, 52.455, 4.53, 7.1, 260.0, "IJMUIDEN"),
            (244_000_105, "DEMO FISHER", 30, 24, 7, 7, 52.56, 4.50, 3.4, 140.0, ""),
            (232_000_106, "DEMO CONTAINER", 79, 366, 51, 0, 52.40, 4.20, 16.8, 205.0, "ROTTERDAM"),
            (244_000_107, "DEMO SAILOR", 36, 12, 4, 8, 52.43, 4.55, 5.2, 335.0, ""),
            (244_000_108, "DEMO MOTORBOAT", 37, 9, 3, 0, 52.50, 4.56, 14.0, 190.0, ""),
            (211_000_109, "DEMO DREDGER", 33, 98, 17, 3, 52.49, 4.48, 2.2, 75.0, "DREDGING"),
            (244_000_110, "DEMO PILOT", 50, 22, 7, 0, 52.46, 4.45, 21.5, 95.0, "PILOT STATION"),
        ];
        for (k, &(mmsi, name, kind, long, wide, status, lat, lon, knots, course, to)) in fleet.iter().enumerate() {
            let (s, c) = f64::to_radians(course as f64).sin_cos();
            let small = matches!(kind, 36 | 37);
            let amplitude = 0.3 / (1.0 + k as f64 * 0.6);
            let (mut t, mut n) = (0.1 + 0.11 * k as f64, k);
            while t < 23.5 {
                // thirty times as fast as real, so that the trails show
                let km = knots as f64 * 1.852 / 3600.0 * t * 30.0;
                let here = Some((lat + km * c / 111.2, lon + km * s / 111.2 / f64::to_radians(lat).cos()));
                let m = match (small, n % 4) {
                    (false, 1) => voyage(mmsi, &format!("DEMO{k}"), name, kind, (long, wide), 4.0 + k as f32, to),
                    (true, 1) => Writer::new(24, mmsi).put(0, 2).text(name, 20).bytes(160),
                    (true, 2) => Writer::new(24, mmsi).put(1, 2).put(kind, 8).put(0, 42).text("DEMO", 7).put(long / 2, 9).put(long - long / 2, 9).put(wide / 2, 6).put(wide - wide / 2, 6).bytes(168),
                    (true, _) => Writer::new(18, mmsi).put(0, 8).put((knots * 10.0) as u32, 10).put(1, 1).place(here).put((course * 10.0) as u32, 12).put(511, 9).bytes(168),
                    _ => position(1, mmsi, status, here, knots, course, course as u32, None),
                };
                send(&mut iq, rate, n % 2, t, &m, amplitude, 80.0 * (k as f64 - 5.0));
                t += 1.2 + 0.2 * rng.uniform();
                n += 1;
            }
        }
        let mark = |mmsi, name: &str, kind, p| Writer::new(21, mmsi).put(kind, 5).text(name, 20).put(1, 1).place(Some(p)).put(0, 30).put(1, 4).put(60, 6).bytes(272);
        for t in [0.7, 12.7] {
            send(&mut iq, rate, 1, t, &mark(992_440_111, "DEMO BUOY N", 30, (52.475, 4.42)), 0.1, 0.0);
            send(&mut iq, rate, 0, t + 0.5, &mark(992_440_112, "DEMO LIGHT", 5, (52.465, 4.535)), 0.1, 0.0);
            let base = Writer::new(4, 2_440_113).put(2027, 14).put(4, 4).put(18, 5).put(12, 5).put(34, 6).put(56, 6).put(1, 1).place(Some((52.46, 4.58))).bytes(168);
            send(&mut iq, rate, 0, t + 0.9, &base, 0.2, 0.0);
            send(&mut iq, rate, 1, t + 1.1, &Writer::new(14, 2_440_113).put(0, 2).text("DEMO: STRONG WIND EXPECTED", 26).bytes(200), 0.2, 0.0);
        }
        let raw: Vec<u8> = iq.iter().flat_map(|x| [x.re, x.im]).map(|v| (v * 128.0 + 127.5).round().clamp(0.0, 255.0) as u8).collect();
        std::fs::write(format!("{dir}/ais-demo_162000000Hz_1024000sps.cu8"), raw).unwrap();
    }
}
