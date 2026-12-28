//! ADS-B mode: aircraft on 1090 MHz.
//!
//! ```text
//! engine thread: IQ ──▶ demod (pulses → bits) ──▶ check (checksum, known address)
//!                                                   │
//!            UI ◀── AdsbStatus twice a second ◀── Tracker (one entry per aircraft) ◀── modes, cpr
//! ```
//!
//! * [`demod`] finds the messages, [`modes`] reads them, [`cpr`] turns two halves into a position,
//!   [`country`] knows which country an address belongs to.
//! * [`Receiver`] here joins them and keeps the list of aircraft.
//!
//! Times are seconds of received signal, not the clock, so a recording gives the same result as
//! the live signal.

pub mod country;
pub mod cpr;
pub mod demod;
pub mod modes;

use crate::dsp::C32;
use modes::{Info, Speed};
use std::collections::{BTreeMap, HashMap};

pub const FREQ: u64 = 1_090_000_000;
/// An aircraft leaves the list this long after its last message.
const FORGET_S: f64 = 300.0;
/// A position older than this no longer helps to decode the next one.
const POSITION_S: f64 = 120.0;
/// Farther than any aircraft can be heard: line of sight ends at about 450 km.
const MAX_RANGE_KM: f64 = 700.0;

/// One aircraft (or a ground vehicle or fixed transmitter).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Aircraft {
    pub icao: u32,
    pub callsign: String,
    pub category: &'static str,
    /// pressure altitude, feet
    pub alt_ft: Option<i32>,
    pub on_ground: bool,
    pub speed_kt: Option<f32>,
    /// None until a velocity arrived; anything but `Ground` is a speed through the air
    pub speed_kind: Option<Speed>,
    pub heading: Option<f32>,
    pub climb_fpm: Option<i32>,
    pub squawk: Option<u16>,
    /// emergency state from ADS-B, 0 = none
    pub emergency: u8,
    /// altitude chosen on the autopilot
    pub target_ft: Option<i32>,
    pub qnh: Option<f32>,
    pub version: Option<u8>,
    pub position: Option<(f64, f64)>,
    pub position_at: f64,
    /// earlier positions, oldest first
    pub trail: Vec<(f64, f64)>,
    /// sends ADS-B; false = only radar replies were heard
    pub adsb: bool,
    pub messages: u64,
    pub level_db: f32,
    pub last: f64,

    // decoding state
    frames: [Option<(f64, bool, cpr::Frame)>; 2],
    /// positions in a row that didn't fit the last one
    misfits: u32,
    altitude_at: f64,
    /// a squawk counts when it arrives twice
    squawk_seen: u16,
}

impl Aircraft {
    /// True for the three emergency codes and for an emergency reported by ADS-B.
    pub fn is_emergency(&self) -> bool {
        self.emergency != 0 || matches!(self.squawk, Some(7500 | 7600 | 7700))
    }
}

/// Engine → UI snapshot.
#[derive(Clone, Debug, Default)]
pub struct AdsbStatus {
    pub serial: u64,
    /// false: the sample rate is too low
    pub rate_ok: bool,
    /// 1090 MHz is inside the received band
    pub in_band: bool,
    /// signal time, for "seen … ago"
    pub now: f64,
    pub aircraft: Vec<Aircraft>,
    pub messages: u64,
    pub per_second: f32,
    pub repaired: u64,
    pub noise_db: f32,
    /// messages by kind
    pub kinds: BTreeMap<&'static str, u64>,
}

/// The whole decoder. Owned by the engine thread while the mode is on.
pub struct Receiver {
    demod: demod::Demod,
    rate: u32,
    tracker: Tracker,
    published: f64,
    /// moments of the messages of the last seconds
    recent: std::collections::VecDeque<f64>,
    serial: u64,
    /// Collect every accepted message in `list` (for the command line).
    pub keep_messages: bool,
    pub list: Vec<Vec<u8>>,
}

impl Receiver {
    pub fn new(rate: u32) -> Self {
        Self {
            demod: demod::Demod::new(rate as f64),
            rate,
            tracker: Tracker::default(),
            published: 0.0,
            recent: Default::default(),
            serial: 0,
            keep_messages: false,
            list: Vec::new(),
        }
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Where the antenna is, if known: needed for aircraft on the ground.
    pub fn set_home(&mut self, home: Option<(f64, f64)>) {
        self.tracker.home = home;
    }

    /// Decodes a block of IQ. Returns a snapshot when it is time for one.
    pub fn process(&mut self, iq: &[C32]) -> Option<AdsbStatus> {
        if self.rate < demod::MIN_RATE {
            self.serial += 1;
            return Some(AdsbStatus { serial: self.serial, in_band: true, ..Default::default() });
        }
        let (tracker, recent, list) = (&mut self.tracker, &mut self.recent, &mut self.list);
        let keep = self.keep_messages;
        tracker.now += iq.len() as f64 / self.rate as f64;
        self.demod.process(iq, &mut |c| {
            let ok = tracker.accept(c);
            if ok {
                recent.push_back(c.time);
                if keep {
                    list.push(c.bytes[..c.len].to_vec());
                }
            }
            ok
        });
        let now = self.tracker.now;
        if now - self.published < 0.5 {
            return None;
        }
        self.published = now;
        self.tracker.forget();
        while self.recent.front().is_some_and(|t| now - t > 5.0) {
            self.recent.pop_front();
        }
        Some(self.status())
    }

    pub fn status(&mut self) -> AdsbStatus {
        self.serial += 1;
        let t = &self.tracker;
        // a first message can still be a chance hit in the noise: show from the second
        let mut aircraft: Vec<Aircraft> = t.aircraft.values().filter(|a| a.messages > 1).cloned().collect();
        aircraft.sort_by_key(|a| a.icao);
        AdsbStatus {
            serial: self.serial,
            rate_ok: true,
            in_band: true,
            now: t.now,
            aircraft,
            messages: t.messages,
            per_second: self.recent.len() as f32 / t.now.clamp(0.5, 5.0) as f32,
            repaired: t.repaired,
            noise_db: 10.0 * self.demod.noise.max(1e-12).log10(),
            kinds: t.kinds.clone(),
        }
    }
}

/// The list of aircraft.
#[derive(Default)]
struct Tracker {
    aircraft: HashMap<u32, Aircraft>,
    home: Option<(f64, f64)>,
    now: f64,
    messages: u64,
    repaired: u64,
    kinds: BTreeMap<&'static str, u64>,
}

impl Tracker {
    /// An address that was heard before and recently enough to trust it.
    fn known(&self, icao: u32) -> bool {
        self.aircraft.get(&icao).is_some_and(|a| a.messages > 1 && self.now - a.last < 60.0)
    }

    /// Checks a candidate; a real message goes into the list.
    fn accept(&mut self, c: &demod::Candidate) -> bool {
        let mut msg = c.bytes;
        let m = &mut msg[..c.len];
        let mut syn = modes::syndrome(m);
        let icao = match modes::df(m) {
            17 | 18 => {
                if syn != 0 {
                    // One wrong bit can be repaired. In the noise some pattern always is one bit
                    // from a message, so only for an aircraft that is known to be there.
                    let Some(bit) = modes::single_error(syn) else { return false };
                    m[bit / 8] ^= 0x80 >> (bit % 8);
                    if !self.known(modes::address(m)) {
                        return false;
                    }
                    syn = 0;
                    self.repaired += 1;
                }
                modes::address(m)
            }
            11 => {
                // the last 7 bits hold the code of the radar that asked, 0 when none did
                let a = modes::address(m);
                if syn != 0 && (syn > 0x7F || !self.known(a)) {
                    return false;
                }
                a
            }
            // replies to a radar: the address is what the checksum leaves over. A wrong bit gives
            // another address, which then isn't a known one
            0 | 4 | 5 | 16 | 20 | 21 if c.clarity > 0.5 && self.known(syn) => syn,
            _ => return false,
        };
        if icao == 0 {
            return false;
        }
        debug_assert!(syn == 0 || !matches!(modes::df(m), 17 | 18));
        self.messages += 1;
        *self.kinds.entry(modes::kind(m)).or_default() += 1;
        self.update(icao, m, c);
        true
    }

    fn update(&mut self, icao: u32, m: &[u8], c: &demod::Candidate) {
        let (t, home) = (c.time, self.home);
        let a = self.aircraft.entry(icao).or_insert_with(|| Aircraft { icao, level_db: c.level_db, ..Default::default() });
        a.messages += 1;
        a.last = t;
        a.level_db += 0.2 * (c.level_db - a.level_db);
        a.adsb |= matches!(modes::df(m), 17 | 18);
        match modes::decode(m) {
            Info::Callsign { name, category } => {
                if !name.is_empty() {
                    a.callsign = name;
                }
                a.category = category;
            }
            Info::Airborne { alt_ft, gnss, cpr } => {
                a.on_ground = false;
                if alt_ft.is_some() && !gnss {
                    a.alt_ft = alt_ft;
                    a.altitude_at = t;
                }
                a.place(t, false, cpr, home);
            }
            Info::Surface { speed_kt, track, cpr } => {
                a.on_ground = true;
                a.alt_ft = None;
                a.climb_fpm = None;
                a.speed_kt = speed_kt;
                a.speed_kind = Some(Speed::Ground);
                a.heading = track.or(a.heading);
                a.place(t, true, cpr, home);
            }
            Info::Velocity { kind, speed_kt, heading, climb_fpm } => {
                a.speed_kind = Some(kind);
                a.speed_kt = speed_kt;
                a.heading = heading.or(a.heading);
                a.climb_fpm = climb_fpm;
            }
            Info::Status { emergency, squawk } => {
                a.emergency = emergency;
                if squawk != 0 {
                    a.squawk = Some(squawk);
                }
            }
            Info::Target { alt_ft, qnh } => {
                a.target_ft = alt_ft;
                a.qnh = qnh;
            }
            Info::Version(v) => a.version = Some(v),
            Info::Altitude(ft) => {
                // A damaged reply can still carry a known address by accident, so an altitude the
                // aircraft can't have reached since the last one is ignored.
                let reach = 500.0 + 200.0 * (t - a.altitude_at);
                if a.alt_ft.is_none_or(|old| ((ft - old).abs() as f64) < reach) && !a.on_ground {
                    a.alt_ft = Some(ft);
                    a.altitude_at = t;
                }
            }
            Info::Squawk(s) => {
                if a.squawk_seen == s {
                    a.squawk = Some(s);
                }
                a.squawk_seen = s;
            }
            Info::Other => {}
        }
    }

    fn forget(&mut self) {
        let now = self.now;
        self.aircraft.retain(|_, a| now - a.last < if a.messages > 1 { FORGET_S } else { 30.0 });
    }
}

impl Aircraft {
    /// A position message arrived: work out where it is.
    fn place(&mut self, t: f64, ground: bool, f: cpr::Frame, home: Option<(f64, f64)>) {
        self.frames[f.odd as usize] = Some((t, ground, f));
        let last = self.position.filter(|_| t - self.position_at < POSITION_S);
        let found = if let Some(p) = last {
            let new = cpr::local(f, p, ground);
            // no aircraft here is faster than 0.7 km/s
            if cpr::distance_bearing(p, new).0 > 1.0 + 0.7 * (t - self.position_at) {
                self.misfits += 1;
                if self.misfits > 3 {
                    // the old position was the wrong one: start again
                    self.position = None;
                    self.trail.clear();
                    self.misfits = 0;
                }
                return;
            }
            Some(new)
        } else {
            // two halves of the same kind, close enough together that the aircraft hardly moved
            match self.frames {
                [Some((te, ge, e)), Some((to, go, o))]
                    if ge == ground && go == ground && (te - to).abs() < if ground { 25.0 } else { 10.0 } =>
                {
                    let near = self.position.or(home);
                    if ground && near.is_none() {
                        None
                    } else {
                        cpr::global(e, o, f.odd, near.filter(|_| ground))
                    }
                }
                _ => None,
            }
        };
        let Some(p) = found else { return };
        if home.is_some_and(|h| cpr::distance_bearing(h, p).0 > MAX_RANGE_KM) {
            return;
        }
        self.misfits = 0;
        self.position = Some(p);
        self.position_at = t;
        // a point every 300 m is enough to draw
        if self.trail.last().is_none_or(|&l| cpr::distance_bearing(l, p).0 > 0.3) {
            self.trail.push(p);
            if self.trail.len() > 2000 {
                self.trail.drain(..500);
            }
        }
    }
}

#[cfg(test)]
pub mod tests {
    use super::demod::tests::{Rng, noise, transmit};
    use super::modes::tests::{hex, seal};
    use super::*;

    /// An airborne position message.
    pub fn position_message(icao: u32, alt_ft: i32, lat: f64, lon: f64, odd: bool) -> Vec<u8> {
        let f = cpr::tests::encode(lat, lon, odd, false);
        let n = ((alt_ft + 1000) / 25) as u64;
        let alt = ((n & 0x7F0) << 1) | 0x10 | (n & 0xF);
        let me = (11u64 << 51) | (alt << 36) | ((odd as u64) << 34) | ((f.lat as u64) << 17) | f.lon as u64;
        let mut m = vec![0x8D];
        m.extend_from_slice(&icao.to_be_bytes()[1..]);
        m.extend_from_slice(&me.to_be_bytes()[1..]);
        m.extend([0; 3]);
        seal(&mut m, 0);
        m
    }

    /// A reply to a radar: altitude (DF4) or squawk (DF5), 13-bit field given.
    fn reply(df: u8, icao: u32, field: u32) -> Vec<u8> {
        let mut m = vec![df << 3, 0, (field >> 8) as u8, field as u8, 0, 0, 0];
        seal(&mut m, icao);
        m
    }

    #[test]
    fn follows_an_aircraft() {
        let rate = 2.4e6;
        let icao = 0x484ABC;
        let mut rng = Rng(5);
        let mut iq = noise((rate * 4.0) as usize, 0.004, &mut rng);
        let p = |k: i32| (52.0 + k as f64 * 0.0005, 4.5 + k as f64 * 0.001);
        for k in 0..12 {
            let (lat, lon) = p(k);
            transmit(&mut iq, rate, 0.1 + 0.25 * k as f64, &position_message(icao, 12_000, lat, lon, k % 2 == 1), 0.05, 1e4);
        }
        for (at, m) in [
            (0.12, hex("8D4840D6202CC371C32CE0576098")),
            (0.22, hex("8D4840D6202CC371C32CE0576098")),
            (3.1, reply(5, icao, 0b0101010101010)),
            (3.2, reply(5, icao, 0b0101010101010)),
            (3.3, reply(5, 0x123456, 0b0101010101010)),
        ] {
            transmit(&mut iq, rate, at, &m, 0.05, -2e4);
        }
        // one with a wrong bit, which is repaired
        let mut bad = position_message(icao, 12_000, p(12).0, p(12).1, false);
        bad[9] ^= 4;
        transmit(&mut iq, rate, 3.4, &bad, 0.05, 0.0);

        let mut r = Receiver::new(rate as u32);
        r.set_home(Some((51.9, 4.4)));
        let mut last = None;
        for b in iq.chunks(120_000) {
            last = r.process(b).or(last);
        }
        let s = r.status();
        assert!(last.is_some());
        assert_eq!((s.aircraft.len(), s.repaired, s.messages), (2, 1, 17));
        let a = s.aircraft.iter().find(|a| a.icao == icao).unwrap();
        assert_eq!((a.alt_ft, a.squawk, a.is_emergency()), (Some(12_000), Some(7700), true));
        let d = cpr::distance_bearing(a.position.unwrap(), p(12)).0;
        assert!(d < 0.02, "{d} km off");
        assert!(a.trail.len() >= 3);
        let klm = s.aircraft.iter().find(|a| a.icao == 0x4840D6).unwrap();
        assert_eq!((klm.callsign.as_str(), klm.position), ("KLM1023", None));
    }

    /// Ten seconds of noise must not give a single aircraft.
    #[test]
    fn noise_gives_nothing() {
        let mut rng = Rng(9);
        let mut r = Receiver::new(2_400_000);
        for _ in 0..100 {
            r.process(&noise(240_000, 0.02, &mut rng));
        }
        let s = r.status();
        assert!(s.aircraft.is_empty(), "{:?}", s.aircraft);
    }

    fn callsign_message(icao: u32, name: &str) -> Vec<u8> {
        let me = format!("{name:8}").bytes().fold(4u64 << 3 | 3, |v, c| v << 6 | (c & 0x3F) as u64);
        let mut m = vec![0x8D];
        m.extend_from_slice(&icao.to_be_bytes()[1..]);
        m.extend_from_slice(&me.to_be_bytes()[1..]);
        m.extend([0; 3]);
        seal(&mut m, 0);
        m
    }

    /// Ground speed (knots) towards `track`, climb in feet per minute.
    fn velocity_message(icao: u32, speed: f64, track: f64, climb: i32) -> Vec<u8> {
        let part = |v: f64| ((v < 0.0) as u64) << 10 | (v.abs().round() as u64 + 1);
        let (s, c) = track.to_radians().sin_cos();
        let vr = ((climb < 0) as u64) << 9 | (climb.unsigned_abs() as u64 / 64 + 1);
        let me = 19u64 << 51 | 1 << 48 | part(speed * s) << 32 | part(speed * c) << 21 | vr << 10;
        let mut m = vec![0x8D];
        m.extend_from_slice(&icao.to_be_bytes()[1..]);
        m.extend_from_slice(&me.to_be_bytes()[1..]);
        m.extend([0; 3]);
        seal(&mut m, 0);
        m
    }

    /// Writes 20 s of invented air traffic, for screenshots and demonstrations:
    /// `ADSB_DEMO=dir cargo test adsb_demo -- --ignored`
    #[test]
    #[ignore]
    fn adsb_demo() {
        let dir = std::env::var("ADSB_DEMO").unwrap();
        let rate = 2.4e6;
        let mut rng = Rng(42);
        let mut iq = noise((rate * 20.0) as usize, 0.012, &mut rng);
        // address, name, lat, lon, feet, knots, track, climb
        let fleet = [
            (0x484F01, "DEMO101", 52.55, 5.35, 36_000, 450.0, 95.0, 0),
            (0x484F02, "DEMO202", 52.05, 4.35, 8_200, 260.0, 40.0, -1_100),
            (0x400F03, "DEMO303", 51.62, 4.90, 38_000, 470.0, 120.0, 0),
            (0x3C0F04, "DEMO404", 52.30, 6.60, 24_000, 410.0, 265.0, 1_800),
            (0x4B0F05, "DEMO505", 51.30, 5.60, 33_000, 440.0, 330.0, 0),
            (0xA00F06, "DEMO606", 52.80, 4.10, 31_000, 480.0, 75.0, 0),
            (0x484F07, "PHTEST", 52.20, 5.15, 1_200, 95.0, 200.0, 0),
            (0x380F08, "", 51.85, 6.10, 39_000, 455.0, 20.0, 0),
        ];
        for (k, &(icao, name, lat, lon, ft, kt, track, climb)) in fleet.iter().enumerate() {
            let (s, c) = f64::to_radians(track).sin_cos();
            let amp = 0.35 / (1.0 + k as f64);
            let mut t = 0.05 + 0.013 * k as f64;
            let mut n = k;
            while t < 19.9 {
                // ten times as fast as real, so that the trails show
                let km = kt * 1.852 / 3600.0 * t * 10.0;
                let (la, lo) = (lat + km * c / 111.2, lon + km * s / 111.2 / f64::to_radians(lat).cos());
                let m = match n % 6 {
                    0 | 3 => position_message(icao, ft, la, lo, false),
                    1 | 4 => position_message(icao, ft, la, lo, true),
                    2 => velocity_message(icao, kt, track, climb),
                    _ if name.is_empty() || n % 12 == 5 => reply(5, icao, if k == 6 { 0b0101010101010 } else { 0b0100000100000 | k as u32 }),
                    _ => callsign_message(icao, name),
                };
                transmit(&mut iq, rate, t, &m, amp, 1e4 * k as f64);
                t += 0.15 + 0.05 * rng.uniform();
                n += 1;
            }
        }
        let raw: Vec<u8> = iq.iter().flat_map(|x| [x.re, x.im]).map(|v| (v * 128.0 + 127.5).round().clamp(0.0, 255.0) as u8).collect();
        std::fs::write(format!("{dir}/demo_1090000000Hz_2400000sps.cu8"), raw).unwrap();
    }
}
