//! Airband list: the air stations around the antenna by name, and which of them were really heard.
//!
//! Three parts:
//! * **The list.** `assets/airband` holds OurAirports' airfield frequencies for the whole world and
//!   two hand-made tables from the Dutch guides (more exact, with military UHF and the en-route
//!   sectors). [`all`] unpacks them once; [`nearby`] picks what is around a position and says what
//!   to expect of each station.
//! * **Heard or not.** [`Listener`] looks at every spectrum frame, whatever the mode, for signals
//!   on the listed channels.
//! * **The watch.** [`Watch`] steps the source through the parts of the band that hold listed
//!   channels, so that all of them get their turn. Like the FM scan it has no thread: the UI loop
//!   calls [`RfaApp::airband_step`] every frame.
//!
//! The position comes from the ADS-B settings. It is only used for the distances here: it isn't
//! logged, and the file with what was heard holds frequencies and times only.

use crate::adsb::cpr::distance_bearing;
use crate::app::RfaApp;
use crate::settings::{Mode, SourceKind};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::Read;
use std::sync::OnceLock;

/// VHF and military UHF, Hz. AM voice in both.
pub const VHF: std::ops::Range<u64> = 118_000_000..137_000_000;
pub const UHF: std::ops::Range<u64> = 225_000_000..400_000_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Service {
    Emergency,
    Tower,
    Approach,
    /// en route: area control and military radar
    Radar,
    Info,
    /// recorded information, on the air all the time
    Atis,
    Ground,
    /// small airfields: radio, CTAF, UNICOM
    Field,
    Other,
}

impl Service {
    pub fn name(self) -> &'static str {
        match self {
            Service::Emergency => "Emergency",
            Service::Tower => "Tower",
            Service::Approach => "Approach",
            Service::Radar => "En route",
            Service::Info => "Information",
            Service::Atis => "Recorded",
            Service::Ground => "Ground",
            Service::Field => "Airfield",
            Service::Other => "Other",
        }
    }
    fn parse(s: &str) -> Service {
        match s {
            "Tower" => Service::Tower,
            "Approach" => Service::Approach,
            "Radar" => Service::Radar,
            "Info" => Service::Info,
            "Atis" => Service::Atis,
            "Ground" => Service::Ground,
            "Field" => Service::Field,
            _ => Service::Other,
        }
    }
    /// Height in metres up to which aircraft typically use the service; 0 = they are on the ground
    /// (or, for recorded information, silent).
    fn aircraft_height(self) -> f64 {
        match self {
            Service::Radar | Service::Emergency => 10_700.0, // 35 000 ft
            Service::Approach | Service::Info => 3_000.0,
            Service::Tower | Service::Other => 1_000.0,
            Service::Field => 500.0,
            Service::Ground | Service::Atis => 0.0,
        }
    }
}

/// Where a list came from, shown in the window.
#[derive(Clone, Debug, Default)]
pub struct Source {
    pub name: String,
    pub date: String,
}

/// One channel of one station.
#[derive(Clone, Debug)]
pub struct Station {
    /// ICAO code of the airfield, or the kind of sector (CTA, UTA, FIR)
    pub code: String,
    /// airfield or sector
    pub place: String,
    pub call: String,
    pub position: (f64, f64),
    /// > 0: a sector, this many km around `position`
    pub radius_km: f64,
    pub service: Service,
    pub military: bool,
    /// the channel as spoken and printed, kHz: "119.480" = 119480
    pub channel: u32,
    /// index into [`List::sources`]
    pub source: usize,
}

impl Station {
    /// The frequency to tune to, Hz.
    pub fn carrier(&self) -> u64 {
        carrier(self.channel)
    }
}

/// Carrier frequency in Hz of a channel given in kHz.
///
/// Since the 8.33 kHz spacing a channel is a name, not a frequency. Every 25 kHz step has four
/// names: …000 is the old 25 kHz channel, …005, …010 and …015 are 8.33 kHz channels at +0, +8.33
/// and +16.67 kHz. So 119.480 is sent on 119.475 MHz. Names on the 25 kHz raster (and all of UHF,
/// which has no 8.33 kHz channels) are plain frequencies.
pub fn carrier(channel_khz: u32) -> u64 {
    let hz = channel_khz as u64 * 1000;
    if !VHF.contains(&hz) {
        return hz;
    }
    let base = (channel_khz / 25) as u64 * 25_000;
    match channel_khz % 25 {
        10 => base + 8_333,
        15 => base + 16_667,
        // …005 is on the raster itself; anything else is no valid name: the nearest thing to it
        0 | 5 => base,
        _ => hz,
    }
}

/// An 8.33 kHz channel (narrow), rather than a 25 kHz one?
pub fn is_narrow(channel_khz: u32) -> bool {
    VHF.contains(&(channel_khz as u64 * 1000)) && channel_khz % 25 != 0
}

/// Everything known, for the whole world.
#[derive(Default)]
pub struct List {
    pub sources: Vec<Source>,
    pub stations: Vec<Station>,
    /// airfield code → position, for typing a code instead of coordinates
    pub airfields: HashMap<String, (f64, f64)>,
}

/// The built-in list, unpacked at first use.
pub fn all() -> &'static List {
    static LIST: OnceLock<List> = OnceLock::new();
    LIST.get_or_init(|| {
        let mut text = String::new();
        flate2::read::GzDecoder::new(&include_bytes!("../assets/airband/ourairports.txt.gz")[..])
            .read_to_string(&mut text)
            .expect("the built-in list is valid");
        build(
            &text,
            &[
                include_str!("../assets/airband/lvnl.csv"),
                include_str!("../assets/airband/milaip.csv"),
                include_str!("../assets/airband/skeyes.csv"),
            ],
        )
    })
}

/// Puts the lists together; `tables` replace what `world` says about the airfields they name.
fn build(world: &str, tables: &[&str]) -> List {
    let mut l = List::default();
    // the airfields a table describes in full: without "~" in front of the code
    let replaced: std::collections::HashSet<&str> = tables
        .iter()
        .flat_map(|t| t.lines())
        .filter(|x| !x.starts_with(['#', '@', '~']))
        .filter_map(|x| x.split('|').next())
        .collect();
    let source = |l: &mut List, line: &str| {
        // "@ name date": the date is the last word
        let (name, date) = line[1..].trim().rsplit_once(' ').unwrap_or((line, ""));
        l.sources.push(Source { name: name.into(), date: date.into() });
    };
    // code → (name, position, military) of the world's airfields
    let mut fields: HashMap<&str, (&str, (f64, f64), bool)> = HashMap::new();
    let mut at = "";
    for line in world.lines() {
        let c: Vec<&str> = line.split('|').collect();
        match c[..] {
            ["A", code, name, lat, lon, mil] => {
                let p = (lat.parse().unwrap_or(0.0), lon.parse().unwrap_or(0.0));
                fields.insert(code, (name, p, mil == "m"));
                l.airfields.insert(code.into(), p);
                at = code;
            }
            ["F", service, call, mhz] if !replaced.contains(at) => {
                let (Some(&(name, position, mil)), Some(channel)) = (fields.get(at), khz(mhz)) else { continue };
                l.stations.push(Station {
                    code: at.into(),
                    place: name.into(),
                    call: call.into(),
                    position,
                    radius_km: 0.0,
                    service: Service::parse(service),
                    military: mil || UHF.contains(&(channel as u64 * 1000)),
                    channel,
                    source: l.sources.len() - 1,
                });
            }
            _ if line.starts_with('@') => source(&mut l, line),
            _ => {}
        }
    }
    for t in tables {
        for line in t.lines() {
            if line.starts_with('@') {
                source(&mut l, line);
            }
            let c: Vec<&str> = line.split('|').collect();
            if line.starts_with(['#', '@']) || c.len() != 9 {
                continue;
            }
            let code = c[0].trim_start_matches('~');
            let (place, position, radius_km) = match (c[2].parse(), c[3].parse(), c[4].parse()) {
                (Ok(lat), Ok(lon), Ok(r)) => (c[1], (lat, lon), r),
                _ => match fields.get(code) {
                    Some(f) => (f.0, f.1, 0.0),
                    None => continue, // the test `tables_are_complete` keeps this from happening
                },
            };
            for channel in c[8].split_whitespace().filter_map(khz) {
                l.stations.push(Station {
                    code: code.into(),
                    place: place.into(),
                    call: c[7].into(),
                    position,
                    radius_km,
                    service: Service::parse(c[5]),
                    military: c[6] == "m",
                    channel,
                    source: l.sources.len() - 1,
                });
            }
        }
    }
    l
}

/// "119.480" → 119480
fn khz(mhz: &str) -> Option<u32> {
    mhz.trim().parse::<f64>().ok().map(|f| (f * 1000.0).round() as u32)
}

/// What to expect of a station at some distance.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Expect {
    /// the station itself and the aircraft that talk to it
    Both,
    /// only the station: ground control, recorded information
    Station,
    /// only the aircraft
    Aircraft,
    No,
}

impl Expect {
    pub fn text(self) -> &'static str {
        match self {
            Expect::Both => "Station and aircraft",
            Expect::Station => "Station",
            Expect::Aircraft => "Aircraft only",
            Expect::No => "Too far",
        }
    }
}

/// Radio horizon in km between two antennas at these heights in metres, over flat ground.
/// 4.12 instead of 3.57 because the air bends the waves a little around the Earth.
fn horizon_km(a: f64, b: f64) -> f64 {
    4.12 * (a.sqrt() + b.sqrt())
}

/// Assumed heights: an antenna under the roof, one on a control tower.
const MY_HEIGHT: f64 = 5.0;
const STATION_HEIGHT: f64 = 15.0;

fn expect(service: Service, distance_km: f64, radius_km: f64) -> Expect {
    // who sends is somewhere in the sector; its transmitters are anywhere, so don't promise them
    if radius_km > 0.0 {
        let d = (distance_km - radius_km).max(0.0);
        return if d <= horizon_km(MY_HEIGHT, service.aircraft_height()) { Expect::Aircraft } else { Expect::No };
    }
    let station = distance_km <= horizon_km(MY_HEIGHT, STATION_HEIGHT);
    let h = service.aircraft_height();
    let aircraft = h > 0.0 && distance_km <= horizon_km(MY_HEIGHT, h);
    match (station, aircraft) {
        (true, true) => Expect::Both,
        (true, false) => Expect::Station,
        (false, true) => Expect::Aircraft,
        (false, false) => Expect::No,
    }
}

/// A row of the window: a station seen from the antenna.
#[derive(Clone, Debug)]
pub struct Row {
    /// index into [`List::stations`], or None for the emergency channels
    pub station: Station,
    /// to the airfield, or to the edge of the sector (0 = inside)
    pub distance_km: f64,
    pub bearing: f64,
    pub expect: Expect,
    /// other stations here on the same carrier: a signal could be any of them
    pub shared: Vec<String>,
}

/// The stations within reach of `home`: first those that can be heard themselves, then those of
/// which only the aircraft can; nearest first in both.
pub fn nearby(list: &List, home: (f64, f64)) -> Vec<Row> {
    let mut rows: Vec<Row> = list
        .stations
        .iter()
        .filter_map(|s| {
            let (d, bearing) = distance_bearing(home, s.position);
            let expect = expect(s.service, d, s.radius_km);
            (expect != Expect::No).then(|| Row {
                station: s.clone(),
                distance_km: (d - s.radius_km).max(0.0),
                bearing,
                expect,
                shared: Vec::new(),
            })
        })
        .collect();
    // the international emergency channels, everywhere
    for (channel, military) in [(121_500, false), (243_000, true)] {
        rows.push(Row {
            station: Station {
                code: String::new(),
                place: "International".into(),
                call: "Emergency".into(),
                position: home,
                radius_km: 0.0,
                service: Service::Emergency,
                military,
                channel,
                source: usize::MAX,
            },
            distance_km: 0.0,
            bearing: 0.0,
            expect: Expect::Aircraft,
            shared: Vec::new(),
        });
    }
    // the stations that can be heard themselves, then those of which only the aircraft can
    let far = |r: &Row| matches!(r.expect, Expect::Aircraft | Expect::No);
    rows.sort_by(|a, b| {
        far(a)
            .cmp(&far(b))
            .then(a.distance_km.total_cmp(&b.distance_km))
            .then(a.station.place.cmp(&b.station.place))
            .then(a.station.service.cmp(&b.station.service))
            .then(a.station.channel.cmp(&b.station.channel))
    });
    // An information service is listed at every airfield it serves ("Langen Information"): keep the
    // nearest. Call signs that say nothing by themselves ("TWR") are different stations.
    let mut seen = std::collections::HashSet::new();
    rows.retain(|r| {
        let call = r.station.call.to_lowercase();
        !call.contains(' ') || seen.insert((r.station.carrier(), call))
    });
    let mut on: HashMap<u64, Vec<String>> = HashMap::new();
    for r in &rows {
        on.entry(r.station.carrier()).or_default().push(label(&r.station));
    }
    for r in &mut rows {
        let me = label(&r.station);
        r.shared = on[&r.station.carrier()].iter().filter(|x| **x != me).cloned().collect();
        r.shared.dedup();
    }
    rows
}

/// "Beek Tower", or "Liège Airport TWR" where the call sign alone says too little.
pub fn label(s: &Station) -> String {
    if s.call.contains(' ') || s.service == Service::Emergency {
        s.call.clone()
    } else {
        format!("{} {}", s.place, s.call)
    }
}

// ---------------------------------------------------------------------------------- heard or not

/// What was heard on one carrier. Saved in airband_heard.json, keyed by the carrier in Hz.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Heard {
    /// Unix time of the last frame with a signal
    pub last: i64,
    /// how often a signal came on
    pub count: u32,
    /// signal to noise of the last and of the strongest time, dB
    pub snr: f32,
    pub best_snr: f32,
    /// On nearly every time we listened. People don't talk like that: it is recorded information
    /// or interference.
    pub constant: bool,
}

/// The state of one carrier while listening.
#[derive(Clone, Debug, Default)]
struct Ear {
    /// frames in a row with a signal
    run: u32,
    /// when that run began, seconds
    since: f64,
    /// counted as heard
    on: bool,
    last_frame: f64,
    /// this look: seconds listened to, and seconds with a signal
    listened: f64,
    busy: f64,
    /// the latest looks, newest in the lowest bit: was there a signal for a good part of it?
    looks: u16,
    n_looks: u32,
}

/// A look is one pass of the watch, or this long when the radio stays on the channel.
const LOOK_S: f64 = 6.0;
/// Shorter ones say too little.
const LOOK_MIN_S: f64 = 0.4;
/// So many looks are needed for an opinion: a busy controller can fill a few in a row.
const LOOKS: u32 = 10;

/// The part of a look with a signal that makes it count: some interference pulses or drifts.
const BUSY: f64 = 0.4;

impl Ear {
    /// Ends a look. Returns whether the signal is a constant one, once that can be told.
    fn close_look(&mut self) -> Option<bool> {
        let (listened, busy) = (std::mem::take(&mut self.listened), std::mem::take(&mut self.busy));
        if listened < LOOK_MIN_S {
            return None;
        }
        self.looks = self.looks << 1 | (busy > BUSY * listened) as u16;
        self.n_looks = (self.n_looks + 1).min(16);
        // 14 of 16: a weak carrier drops below the threshold now and then
        (self.n_looks >= LOOKS).then(|| self.looks.count_ones() as f32 >= 0.85 * self.n_looks as f32)
    }
}

/// Looks for signals on the listed carriers in the spectrum frames.
#[derive(Default)]
pub struct Listener {
    pub heard: HashMap<u64, Heard>,
    ears: HashMap<u64, Ear>,
    dirty: bool,
    saved_at: f64,
}

/// A signal has to stay this long: shorter ones are clicks and passing interference.
const MIN_S: f64 = 0.25;
const MIN_FRAMES: u32 = 3;
/// Longer without a frame (retuned, stopped): what follows is a new signal.
const GAP_S: f64 = 1.0;

/// Signal to noise in dB of a carrier near `f`, or None where the frame can't tell.
///
/// The noise is the median within 150 kHz, so other stations don't raise it. The strongest bin of
/// the channel must also top what lies just outside: otherwise it is the skirt of a neighbour.
pub fn snr_at(db: &[f32], center: f64, rate: f64, f: f64, narrow: bool, dc: f64, edge: f64) -> Option<f32> {
    let off = f - center;
    if db.len() < 64 || off.abs() < dc || off.abs() > edge {
        return None;
    }
    let bin = rate / db.len() as f64;
    let at = |hz: f64| ((hz / rate + 0.5) * db.len() as f64).round() as isize;
    let max = |a: f64, b: f64| -> f32 {
        let (a, b) = (at(a).max(0) as usize, (at(b).max(0) as usize).min(db.len() - 1));
        db.get(a..=b).unwrap_or(&[]).iter().copied().fold(f32::NEG_INFINITY, f32::max)
    };
    // half the search width: the receiver's own error, and on 25 kHz channels the offset carriers
    // (up to 7.5 kHz beside it) of stations that cover a large area with several transmitters
    let half = if narrow { 3_500.0f64 } else { 9_000.0 }.max(bin);
    let peak = max(off - half, off + half);
    let beside = max(off - half - 4_000.0, off - half - bin).max(max(off + half + bin, off + half + 4_000.0));
    if beside >= peak {
        return Some(0.0);
    }
    let (a, b) = (at(off - 150e3).max(0) as usize, (at(off + 150e3).max(0) as usize).min(db.len() - 1));
    let mut v = db[a..=b].to_vec();
    let mid = v.len() / 2;
    let (_, noise, _) = v.select_nth_unstable_by(mid, f32::total_cmp);
    Some(peak - *noise)
}

/// The part of a frame that can be trusted, as fractions of the sample rate from its centre: not
/// the DC spike in the middle, not the slopes of the filter at the edges.
const DC: f64 = 0.02;
const EDGE: f64 = 0.36;

impl Listener {
    pub fn load() -> Self {
        let heard = crate::config_dir()
            .and_then(|d| std::fs::read_to_string(d.join("airband_heard.json")).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        Self { heard, ..Default::default() }
    }

    /// Saves now and then, and at the end (`now` = infinity).
    pub fn save(&mut self, now: f64) {
        if !self.dirty || now - self.saved_at < 30.0 {
            return;
        }
        self.dirty = false;
        self.saved_at = now;
        if let (Some(d), Ok(t)) = (crate::config_dir(), serde_json::to_string(&self.heard)) {
            let _ = std::fs::create_dir_all(&d);
            let _ = std::fs::write(d.join("airband_heard.json"), t);
        }
    }

    pub fn clear(&mut self) {
        self.heard.clear();
        self.ears.clear();
        self.dirty = true;
        self.saved_at = f64::NEG_INFINITY;
    }

    /// One spectrum frame. `now` counts seconds, `unix` is the wall clock.
    #[allow(clippy::too_many_arguments)]
    pub fn frame(&mut self, now: f64, unix: i64, db: &[f32], center: f64, rate: f64, channels: &[(u64, bool)], threshold_db: f32) {
        for &(f, narrow) in channels {
            let Some(snr) = snr_at(db, center, rate, f as f64, narrow, DC * rate, EDGE * rate) else { continue };
            let e = self.ears.entry(f).or_default();
            let gap = now - e.last_frame;
            e.last_frame = now;
            let away = gap > GAP_S || gap < 0.0;
            if away || e.listened >= LOOK_S {
                if let (Some(c), Some(h)) = (e.close_look(), self.heard.get_mut(&f)) {
                    self.dirty |= h.constant != c;
                    h.constant = c;
                }
            }
            if away {
                e.run = 0;
                e.on = false;
            } else {
                e.listened += gap;
            }
            // once on, a few dB less will do: speech and flutter make the level go up and down
            if snr < threshold_db - if e.on { 4.0 } else { 0.0 } {
                e.run = 0;
                e.on = false;
                continue;
            }
            if e.run == 0 {
                e.since = now;
            } else {
                e.busy += gap;
            }
            e.run += 1;
            if e.run < MIN_FRAMES || now - e.since < MIN_S {
                continue;
            }
            let h = self.heard.entry(f).or_default();
            if !e.on {
                e.on = true;
                h.count += 1;
                h.snr = 0.0;
            }
            h.last = unix;
            h.snr = h.snr.max(snr);
            h.best_snr = h.best_snr.max(snr);
            self.dirty = true;
        }
    }

    /// Is there a signal at this moment?
    pub fn on_air(&self, f: u64, now: f64) -> bool {
        self.ears.get(&f).is_some_and(|e| e.on && now - e.last_frame < GAP_S)
    }

    /// Probably interference: see `Heard::constant`. Recorded information (ATIS) is constant too,
    /// so the caller leaves that out.
    pub fn constant(&self, f: u64) -> bool {
        self.heard.get(&f).is_some_and(|h| h.constant)
    }

    /// Was this station heard, as far as we can tell?
    pub fn heard_station(&self, s: &Station) -> bool {
        self.heard.get(&s.carrier()).is_some_and(|h| h.count > 0 && (!h.constant || s.service == Service::Atis))
    }
}

// --------------------------------------------------------------------------------------- watching

/// Centre frequencies from which every carrier in `f` (sorted) can be seen at sample rate `rate`.
pub fn windows(f: &[u64], rate: f64) -> Vec<u64> {
    let sees = |c: f64, f: u64| {
        let o = (f as f64 - c).abs();
        // a margin, because the centre is rounded and carriers have some width
        o > DC * rate + 10e3 && o < EDGE * rate - 10e3
    };
    let mut left = f.to_vec();
    let mut out = Vec::new();
    while let Some(&first) = left.first() {
        // of the centres that show the lowest carrier left, take the one that shows most
        let c = (0..32)
            .map(|k| {
                let o = EDGE * rate - 20e3 - k as f64 / 31.0 * ((EDGE - DC) * rate - 40e3);
                ((first as f64 + o) / 1000.0).round() * 1000.0
            })
            // (max_by_key returns the last of equals, so go through them backwards)
            .rev()
            .max_by_key(|&c| left.iter().filter(|&&x| sees(c, x)).count())
            .unwrap_or(first as f64);
        let before = left.len();
        left.retain(|&x| !sees(c, x));
        if left.len() == before {
            left.remove(0); // can't happen at the rates the radios have; never loop forever
        }
        out.push(c as u64);
    }
    out
}

/// The band watch while it runs.
pub struct Watch {
    pub centers: Vec<u64>,
    pub at: usize,
    since: f64,
    /// carriers the windows were made for
    for_channels: Vec<(u64, bool)>,
    rate: u32,
    prev: Previous,
}

/// What to put back afterwards.
struct Previous {
    mode: Mode,
    channel: u64,
    frequency: u64,
    rate: u32,
    fft_size: usize,
}

/// Listening time per window, after settling: long enough to notice a call, short enough to be back
/// before the next one is over.
const DWELL_S: f64 = 0.85;
/// After a retune the radio needs a moment, and older frames are still under way.
const SETTLE_S: f64 = 0.35;
/// The same over a network, where a second of older samples can be queued up.
const SETTLE_TCP_S: f64 = 1.2;

fn settle_s(kind: SourceKind) -> f64 {
    if kind == SourceKind::RtlTcp { SETTLE_TCP_S } else { SETTLE_S }
}

/// Settings of the window (kept in Settings).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct AirbandConfig {
    pub civil: bool,
    pub military: bool,
    pub vhf: bool,
    pub uhf: bool,
    pub heard_only: bool,
    pub service: Option<Service>,
    pub max_km: f64,
    pub threshold_db: f32,
    /// names above the signals in the spectrum
    pub labels: bool,
    /// the user's own stations and changes
    pub own: Vec<OwnStation>,
    /// hidden: (code, call sign, channel in kHz)
    pub hidden: Vec<(String, String, u32)>,
}

/// A station added by hand.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct OwnStation {
    pub name: String,
    /// kHz
    pub channel: u32,
    pub military: bool,
}

impl Default for AirbandConfig {
    fn default() -> Self {
        Self {
            civil: true,
            military: true,
            vhf: true,
            uhf: true,
            heard_only: false,
            service: None,
            max_km: 100.0,
            threshold_db: 10.0,
            labels: true,
            own: Vec::new(),
            hidden: Vec::new(),
        }
    }
}

impl AirbandConfig {
    /// Everything but "heard only", which must not decide what is listened to.
    fn wants(&self, r: &Row) -> bool {
        let s = &r.station;
        (if s.military { self.military } else { self.civil })
            && (if UHF.contains(&s.carrier()) { self.uhf } else { self.vhf })
            && self.service.is_none_or(|x| x == s.service)
            && r.distance_km <= self.max_km
            && !self.is_hidden(s)
    }
    pub fn is_hidden(&self, s: &Station) -> bool {
        self.hidden.iter().any(|h| h.2 == s.channel && h.0 == s.code && h.1 == s.call)
    }
}

/// The rows for the current settings, made again only when something they depend on changes.
#[derive(Default)]
pub struct Rows {
    made_for: Option<(Option<(f64, f64)>, AirbandConfig)>,
    /// all in reach that pass the filters
    pub rows: Vec<Row>,
    /// their carriers, sorted: (Hz, is it an 8.33 kHz channel)
    pub channels: Vec<(u64, bool)>,
}

impl RfaApp {
    /// Brings `airband_rows` up to date.
    pub fn airband_refresh(&mut self) {
        let key = (self.s.adsb.home, self.s.airband.clone());
        if self.airband_rows.made_for.as_ref() == Some(&key) {
            return;
        }
        let mut rows = match key.0 {
            Some(home) => nearby(all(), home),
            None => Vec::new(),
        };
        // the user's own come first
        let own = key.1.own.iter().map(|o| Row {
            station: Station {
                code: String::new(),
                place: "Added by you".into(),
                call: o.name.clone(),
                position: key.0.unwrap_or_default(),
                radius_km: 0.0,
                service: Service::Other,
                military: o.military,
                channel: o.channel,
                source: usize::MAX,
            },
            distance_km: 0.0,
            bearing: 0.0,
            expect: Expect::Both,
            shared: Vec::new(),
        });
        rows.splice(0..0, own.collect::<Vec<_>>());
        rows.retain(|r| key.1.wants(r));
        // a carrier with both a wide and a narrow name is searched as a wide one
        let mut channels: Vec<(u64, bool)> = rows.iter().map(|r| (r.station.carrier(), is_narrow(r.station.channel))).collect();
        channels.sort();
        channels.dedup_by_key(|c| c.0);
        self.airband_rows = Rows { made_for: Some(key), rows, channels };
    }

    /// Spectrum frames from the engine, in any mode with a plain spectrum.
    pub fn airband_frames(&mut self, frames: &[crate::engine::SpectrumFrame]) {
        // a recording isn't what is on the air now; the analyser's frames are calibrated and swept
        if self.s.source.kind == SourceKind::File || self.s.mode == Mode::Sa || self.airband_rows.channels.is_empty() {
            return;
        }
        let now = self.now();
        let mut center = None;
        if let Some(w) = &self.airband_watch {
            if now - w.since < settle_s(self.s.source.kind) {
                return;
            }
            center = w.centers.get(w.at).copied();
        }
        let unix = chrono::Local::now().timestamp();
        // the frames came in since the last call; spread them over that time
        let step = 1.0 / self.s.display.frame_rate.max(1) as f64;
        for (k, f) in frames.iter().enumerate() {
            if center.is_some_and(|c| (f.center - c as f64).abs() > 500.0) {
                continue; // still from the previous window
            }
            let t = now - (frames.len() - 1 - k) as f64 * step;
            self.airband.frame(t, unix, &f.db, f.center, f.rate, &self.airband_rows.channels, self.s.airband.threshold_db);
        }
        self.airband.save(now);
    }

    pub fn start_airband_watch(&mut self) {
        self.airband_refresh();
        if self.s.source.kind == SourceKind::File {
            self.toast("Choose a radio on the Source tab: a recording can't be watched.");
            return;
        }
        if self.airband_rows.channels.is_empty() {
            self.toast("No stations to watch: set the antenna position or widen the filters.");
            return;
        }
        if self.scan.is_some() {
            self.stop_scan();
        }
        self.stop_fm_scan(false);
        let mode = self.s.mode;
        // leaving a mode with settings of its own first puts back what it had replaced
        self.set_mode(Mode::Off);
        let prev = Previous {
            mode,
            channel: self.s.channel_freq,
            frequency: self.s.source.frequency,
            rate: self.s.source.sample_rate,
            fft_size: self.s.display.fft_size,
        };
        // fast enough to see much at once, slow enough for any PC
        let rate = if self.s.source.kind == SourceKind::HackRf { 10_000_000 } else { 2_400_000 };
        self.s.source.sample_rate = rate;
        // bins of at most 1.5 kHz, to tell 8.33 kHz channels apart
        self.s.display.fft_size = self.s.display.fft_size.max(if rate > 5_000_000 { 8192 } else { 2048 });
        self.airband_watch = Some(Watch {
            centers: Vec::new(),
            at: 0,
            since: self.now(),
            for_channels: Vec::new(),
            rate,
            prev,
        });
        if !self.running {
            self.start();
        }
        self.airband_step();
    }

    pub fn stop_airband_watch(&mut self) {
        let Some(w) = self.airband_watch.take() else { return };
        self.s.source.sample_rate = w.prev.rate;
        self.s.source.frequency = w.prev.frequency;
        self.s.channel_freq = w.prev.channel;
        self.s.display.fft_size = w.prev.fft_size;
        if self.s.mode == Mode::Off {
            self.set_mode(w.prev.mode);
        }
    }

    /// Called every UI frame: moves the watch on to the next window.
    pub fn airband_step(&mut self) {
        self.airband_refresh();
        if std::mem::take(&mut self.auto_airband) {
            self.start_airband_watch();
        }
        let now = self.now();
        let Some(w) = &mut self.airband_watch else { return };
        // the user took over: another mode, rate, radio or frequency
        let took_over = self.s.mode != Mode::Off
            || self.s.source.sample_rate != w.rate
            || self.s.source.kind == SourceKind::File
            || w.centers.get(w.at).is_some_and(|&c| c != self.s.source.frequency);
        if took_over {
            // keep what they chose, put back only what they didn't touch
            let w = self.airband_watch.take().unwrap();
            self.s.display.fft_size = w.prev.fft_size;
            if self.s.source.sample_rate == w.rate {
                self.s.source.sample_rate = w.prev.rate;
            }
            self.ensure_channel_in_band();
            return;
        }
        let changed = w.for_channels != self.airband_rows.channels;
        if changed {
            w.for_channels = self.airband_rows.channels.clone();
            let f: Vec<u64> = w.for_channels.iter().map(|c| c.0).collect();
            w.centers = windows(&f, w.rate as f64);
            w.at = 0;
        } else if now - w.since < settle_s(self.s.source.kind) + DWELL_S || !self.running {
            return;
        } else if w.centers.len() > 1 {
            w.at = (w.at + 1) % w.centers.len();
        } else {
            return; // everything is in one window: just stay
        }
        w.since = now;
        if let Some(&c) = w.centers.get(w.at) {
            self.s.source.frequency = c;
            self.s.channel_freq = c;
        }
    }

    /// Tunes to a station: AM, on the carrier, as wide as the channel.
    pub fn tune_airband(&mut self, channel_khz: u32) {
        self.stop_airband_watch();
        self.set_mode(Mode::Am);
        self.s.set_width(Mode::Am, if is_narrow(channel_khz) { 4_000 } else { 8_000 });
        self.set_channel(carrier(channel_khz));
        if !self.running {
            self.start();
        }
    }

    /// Names for the spectrum: (Hz, name, heard now), one per carrier.
    pub fn airband_labels(&self) -> Vec<(f64, String, bool)> {
        if !self.s.airband.labels || !matches!(self.s.mode, Mode::Off | Mode::Am) {
            return Vec::new();
        }
        let now = self.now();
        let (lo, hi) = (self.view.center - self.view.rate / 2.0, self.view.center + self.view.rate / 2.0);
        let mut out: Vec<(f64, String, bool)> = Vec::new();
        for r in &self.airband_rows.rows {
            let f = r.station.carrier();
            if (f as f64) < lo || f as f64 > hi || out.iter().any(|x| x.0 == f as f64) {
                continue; // the nearest station on a carrier gives it its name
            }
            let more = if r.shared.is_empty() { String::new() } else { format!(" +{}", r.shared.len()) };
            let on = self.airband.on_air(f, now) && self.airband.heard_station(&r.station);
            out.push((f as f64, label(&r.station) + &more, on));
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The reference point of an airport, not anyone's home.
    const EHBK: (f64, f64) = (50.9157, 5.7769);

    #[test]
    fn channel_names() {
        assert_eq!(carrier(119_480), 119_475_000);
        assert_eq!(carrier(119_475), 119_475_000);
        assert_eq!(carrier(131_010), 131_008_333);
        assert_eq!(carrier(136_015), 136_016_667);
        assert_eq!(carrier(121_500), 121_500_000);
        assert_eq!(carrier(340_850), 340_850_000);
        // …060 and …090 (+8.33 in their 25 kHz step)
        assert_eq!(carrier(118_060), 118_058_333);
        assert!(is_narrow(119_480) && !is_narrow(119_475) && !is_narrow(284_475));
    }

    #[test]
    fn tables_are_complete() {
        let l = all();
        assert_eq!(l.sources.len(), 4);
        assert!(l.stations.len() > 25_000, "{}", l.stations.len());
        for t in [
            include_str!("../assets/airband/lvnl.csv"),
            include_str!("../assets/airband/milaip.csv"),
            include_str!("../assets/airband/skeyes.csv"),
        ] {
            for line in t.lines().filter(|x| !x.starts_with(['#', '@'])) {
                let c: Vec<&str> = line.split('|').collect();
                assert_eq!(c.len(), 9, "{line}");
                assert!(!c[4].is_empty() || l.airfields.contains_key(c[0].trim_start_matches('~')), "no position: {line}");
                assert!(Service::parse(c[5]).name() != "Other", "{line}");
                for m in c[8].split_whitespace() {
                    let hz = carrier(khz(m).unwrap());
                    assert!(VHF.contains(&hz) || UHF.contains(&hz), "{line}");
                    // every VHF channel must have a valid name
                    let k = khz(m).unwrap() % 25;
                    assert!(UHF.contains(&hz) || [0, 5, 10, 15].contains(&k), "{line}");
                }
            }
        }
    }

    #[test]
    fn around_beek() {
        let rows = nearby(all(), EHBK);
        let find = |call: &str, ch: u32| rows.iter().find(|r| r.station.call == call && r.station.channel == ch);
        let tower = find("Beek Tower", 119_480).expect("the tower");
        assert!(tower.distance_km < 2.0 && tower.expect == Expect::Both);
        // the Dutch table replaces OurAirports, and brings the approach that is missing there
        assert!(find("BEEK Tower", 119_480).is_none());
        assert!(find("Beek Approach", 123_980).is_some());
        // Volkel, 80 km: military UHF, only the aircraft
        let v = find("Volkel Tower", 291_100).expect("Volkel");
        assert!(v.station.military && v.expect == Expect::Aircraft);
        // the sector over the southeast of the Netherlands
        assert!(find("Maastricht Radar", 128_790).is_some());
        // and the one straight overhead, from the Belgian guide
        assert!(find("Maastricht Radar", 132_855).is_some_and(|r| r.expect == Expect::Aircraft));
        assert!(find("Maastricht Radar", 133_355).is_some());
        // a ground controller 80 km away can't be heard
        assert!(find("Volkel Ground", 386_775).is_none());
        // many military towers share 122.100
        let shared = find("Eindhoven Tower", 122_100).expect("Eindhoven");
        assert!(shared.shared.len() > 3, "{:?}", shared.shared);
        // Beek's own tower on top, then nearest first; the aircraft-only ones after the others
        assert_eq!(rows[0].station.call, "Beek Tower");
        let n = rows.iter().take_while(|r| r.expect != Expect::Aircraft).count();
        assert!(rows[n..].iter().all(|r| r.expect == Expect::Aircraft));
        for part in [&rows[..n], &rows[n..]] {
            assert!(part.windows(2).all(|w| w[0].distance_km <= w[1].distance_km));
        }
        // an information service that every airfield lists comes only once
        assert_eq!(rows.iter().filter(|r| r.station.call == "Langen Information" && r.station.channel == 129_875).count(), 1);
    }

    #[test]
    fn every_station_gets_a_window() {
        let rows = nearby(all(), EHBK);
        let mut f: Vec<u64> = rows.iter().map(|r| r.station.carrier()).collect();
        f.sort();
        f.dedup();
        for rate in [2_400_000.0, 10_000_000.0] {
            let w = windows(&f, rate);
            for &x in &f {
                assert!(
                    w.iter().any(|&c| {
                        let o = (x as f64 - c as f64).abs();
                        o >= DC * rate && o <= EDGE * rate
                    }),
                    "{x} at {rate}"
                );
            }
            let vhf = w.iter().filter(|&&c| c < 150_000_000).count();
            println!("{rate}: {} windows, {vhf} on VHF, {} carriers", w.len(), f.len());
            assert!(vhf <= if rate > 5e6 { 5 } else { 16 }, "{vhf}");
        }
    }

    /// Noise like the engine's averaged spectra, with carriers (Hz from the centre, dB over noise).
    fn frame(seed: &mut u64, carriers: &[(f64, f32)]) -> Vec<f32> {
        const N: usize = 8192;
        const RATE: f64 = 10e6;
        let mut rnd = || {
            // xorshift
            *seed ^= *seed << 13;
            *seed ^= *seed >> 7;
            *seed ^= *seed << 17;
            (*seed >> 11) as f64 / (1u64 << 53) as f64
        };
        let mut p: Vec<f64> = (0..N).map(|_| (0..3).map(|_| -rnd().max(1e-12).ln()).sum::<f64>() / 3.0).collect();
        for &(off, db) in carriers {
            let b = ((off / RATE + 0.5) * N as f64).round() as usize;
            let a = 10f64.powf(db as f64 / 10.0);
            // the window function spreads a carrier over a few bins
            for (d, w) in [(0, 1.0), (1, 0.4), (2, 0.02)] {
                p[b + d] += a * w;
                if d > 0 {
                    p[b - d] += a * w;
                }
            }
        }
        p.iter().map(|x| -90.0 + 10.0 * x.log10() as f32).collect()
    }

    #[test]
    fn hears_calls_and_nothing_else() {
        let mut seed = 0x1234_5678_9abc_def1;
        let center = 122e6;
        // 40 channels; a call on one from t = 2 s to 5 s, a click on another at 6 s
        let ch: Vec<(u64, bool)> = (0..40).map(|k| (119_000_000 + 25_000 * k, true)).collect();
        let (call, click) = (ch[10].0, ch[20].0);
        let mut l = Listener::default();
        for i in 0..900 {
            let t = i as f64 / 30.0;
            let mut c = vec![];
            if (2.0..5.0).contains(&t) {
                c.push((call as f64 - center, 20.0));
            }
            if (6.0..6.1).contains(&t) {
                c.push((click as f64 - center, 30.0));
            }
            let db = frame(&mut seed, &c);
            l.frame(t, 1000 + t as i64, &db, center, 10e6, &ch, 10.0);
            if i == 120 {
                assert!(l.on_air(call, t));
            }
        }
        assert_eq!(l.heard.len(), 1, "{:?}", l.heard);
        let h = &l.heard[&call];
        assert!((1..=2).contains(&h.count) && (14.0..26.0).contains(&h.snr), "{h:?}");
        assert!((1004..=1005).contains(&h.last));
        assert!(!l.on_air(call, 30.0) && !l.constant(call));
    }

    #[test]
    fn neighbour_and_constant_signals() {
        let mut seed = 99;
        let center = 122e6;
        // a strong station 8.33 kHz beside a listed one must not be taken for it
        let (listed, beside) = (carrier(119_010), carrier(119_005));
        let ch = [(listed, true), (beside, true)];
        let mut l = Listener::default();
        for i in 0..30 * 70 {
            let db = frame(&mut seed, &[(beside as f64 - center, 40.0)]);
            l.frame(i as f64 / 30.0, 0, &db, center, 10e6, &ch, 10.0);
        }
        assert!(l.heard.contains_key(&beside) && !l.heard.contains_key(&listed));
        assert!(l.constant(beside));
        // a watch passes by for 0.85 s every 20 s: a carrier, a weak one that is sometimes missed,
        // a busy controller who talks six passes in ten, and interference with gaps
        let ch: Vec<(u64, bool)> = [119_005, 120_005, 121_005, 120_505].map(|k| (carrier(k), true)).to_vec();
        let mut l = Listener::default();
        for pass in 0..17 {
            for i in 0..25 {
                let mut c = vec![(ch[0].0 as f64 - center, 25.0)];
                if pass % 8 != 3 {
                    c.push((ch[1].0 as f64 - center, 16.0));
                }
                if pass % 5 < 3 {
                    c.push((ch[2].0 as f64 - center, 25.0));
                }
                if !(8..16).contains(&i) {
                    c.push((ch[3].0 as f64 - center, 20.0));
                }
                l.frame(pass as f64 * 20.0 + i as f64 / 30.0, 0, &frame(&mut seed, &c), center, 10e6, &ch, 10.0);
            }
            if pass == 9 {
                assert!(!l.constant(ch[0].0), "too early to tell");
            }
        }
        assert!(l.constant(ch[0].0) && l.constant(ch[1].0) && !l.constant(ch[2].0) && l.constant(ch[3].0));
        assert_eq!(l.heard.len(), 4);
        // out of the trusted part of the frame: no opinion
        assert!(snr_at(&frame(&mut seed, &[]), center, 10e6, center, true, 2e5, 3.6e6).is_none());
    }
}
