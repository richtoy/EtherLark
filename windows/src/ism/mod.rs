//! ISM mode: everything the short-range devices in one band send, in one table. Receive only.
//!
//! ```text
//!                       ┌▶ remote::Receiver ─┐
//! engine thread: IQ ────┼▶ sensor::Receiver ─┼▶ IsmStatus ──▶ UI: devices() or messages() ──▶ filter ──▶ table
//!                       └▶ home::Receiver ───┘
//!                         a thread for each
//! ```
//!
//! REMOTE, SENSOR and HOME were modes of their own before. All decoders get the same samples. So
//! the times they give count from the same moment and can be compared. A [`Receiver`] is for one centre
//! frequency and one rate: after a change of band a new one starts, with an empty list.
//!
//! **Privacy.** Codes, numbers and addresses stay in memory. The settings file keeps which
//! devices are hidden, but only a [`mark`] of 16 bits for each: enough to know a hidden device again,
//! too little to tell its number, as thousands of numbers have the same mark.

use crate::dsp::C32;
use crate::home::{self, HomeStatus, Packet, Seen, To};
use crate::remote::{self, Message, RemoteStatus};
use crate::settings::SourceKind;
use crate::sensor::{self, Kind, Sensor, SensorStatus};
use crossbeam_channel::{self as channel, Sender};
use std::collections::{BTreeMap, VecDeque};
use std::sync::Arc;

/// Bands: name, frequency, what is there. 868.80 MHz has all three smart home channels, 868.0 to 868.6 MHz with the
/// sensors and remotes, and nothing in the middle, where receivers have a carrier of their own.
pub const BANDS: [(&str, u64, &str); 5] = [
    ("433", 433_920_000, "most remotes, weather stations and tyre sensors in Europe"),
    ("868", 868_800_000, "Tado and Z-Wave, newer weather stations and gates in Europe"),
    ("315", 315_000_000, "remotes and tyre sensors in America and Japan"),
    ("390", 390_000_000, "garage doors in America"),
    ("2450", remote::lamp::FREQ, "lamps of Lalumi / Brilliant (LD201594)"),
];

/// The band that a frequency lies in, or else the frequency itself.
pub fn preset(f: u64) -> u64 {
    BANDS.iter().map(|b| b.1).find(|b| b.abs_diff(f) < 1_000_000).unwrap_or(f)
}

/// Can this source be tuned there? Of the bands, only the one at 2.4 GHz needs a HackRF.
pub fn reaches(kind: SourceKind, f: u64) -> bool {
    f < 1_800_000_000 || matches!(kind, SourceKind::HackRf | SourceKind::File)
}

/// Is one of the smart home channels in the band around this frequency?
pub fn has_smart_home(f: u64) -> bool {
    home::CHANNELS.iter().any(|c| (c.1 - f as f64).abs() < 1.08e6)
}

/// Transmissions of sensors kept, newest first.
const KEEP: usize = 300;
/// Snapshots follow each other after this time at least, seconds.
const PUBLISH_S: f64 = 0.25;
/// A sensor whose checksum has this many bits is believed rather than a remote without one.
const SURE_BITS: u8 = 12;

/// An unknown signal is shown after this time, seconds: the sensor decoder may still find out what it is.
const WAIT_S: f64 = 1.5;

/// One transmission of a sensor.
#[derive(Clone, Debug)]
pub struct Heard {
    /// as it was then; `last` moves on with the repeats
    pub sensor: Sensor,
    pub first: f64,
}

/// Engine → UI snapshot.
#[derive(Clone, Debug, Default)]
pub struct IsmStatus {
    pub serial: u64,
    /// seconds of signal
    pub now: f64,
    pub remote: RemoteStatus,
    pub sensor: SensorStatus,
    /// newest first; `sensor` only has the latest values of each
    pub heard: VecDeque<Heard>,
    pub home: HomeStatus,
}

/// A decoder on a thread of its own. All three together take half a processor core or more, and the engine
/// thread has the spectrum to do as well.
struct Worker<S> {
    blocks: Sender<Arc<Vec<C32>>>,
    results: channel::Receiver<S>,
}

impl<S: Send + 'static> Worker<S> {
    fn new(mut decode: impl FnMut(&[C32]) -> Option<S> + Send + 'static) -> Self {
        // A decoder looks at its last second in one go. The blocks of that time wait here.
        let (blocks, todo) = channel::bounded::<Arc<Vec<C32>>>(64);
        let (done, results) = channel::unbounded();
        // it ends when `blocks` is dropped
        std::thread::spawn(move || {
            for b in todo {
                if let Some(s) = decode(&b)
                    && done.send(s).is_err()
                {
                    break;
                }
            }
        });
        Self { blocks, results }
    }
}

/// The three decoders. Owned by the engine thread while the mode is on.
pub struct Receiver {
    rate: u32,
    center: f64,
    remote: Worker<RemoteStatus>,
    sensor: Worker<SensorStatus>,
    home: Worker<HomeStatus>,
    samples: u64,
    status: IsmStatus,
    news: bool,
    published: f64,
}

impl Receiver {
    pub fn new(rate: u32, center: f64) -> Self {
        let r = rate as f64;
        let mut remote = remote::Receiver::default();
        let mut sensor = sensor::Receiver::default();
        let mut home = home::Receiver::new(rate);
        Self {
            rate,
            center,
            remote: Worker::new(move |iq| remote.process(iq, r, center, 0.0)),
            sensor: Worker::new(move |iq| sensor.process(iq, r, center, 0.0)),
            home: Worker::new(move |iq| home.process(iq, center)),
            samples: 0,
            status: Default::default(),
            news: false,
            published: 0.0,
        }
    }

    /// Made for this rate and frequency?
    pub fn fits(&self, rate: u32, center: f64) -> bool {
        self.rate == rate && self.center == center
    }

    /// Hands a block of the band to the decoders, and returns what they found in earlier ones.
    pub fn process(&mut self, iq: &[C32]) -> Option<IsmStatus> {
        self.samples += iq.len() as u64;
        self.status.now = self.samples as f64 / self.rate as f64;
        let block = Arc::new(iq.to_vec());
        // at 2.4 GHz only the lamp remotes are looked for: the others would only find Wi-Fi
        let n = if self.center > 1e9 { 1 } else { 3 };
        for to in [&self.remote.blocks, &self.sensor.blocks, &self.home.blocks].into_iter().take(n) {
            // fails only when a decoder has crashed; the others go on
            let _ = to.send(block.clone());
        }
        while let Ok(s) = self.remote.results.try_recv() {
            self.take_remote(s);
        }
        while let Ok(s) = self.sensor.results.try_recv() {
            self.take_sensor(s);
        }
        while let Ok(s) = self.home.results.try_recv() {
            self.take_home(s);
        }
        if !self.news || self.status.now - self.published < PUBLISH_S {
            return None;
        }
        self.published = self.status.now;
        self.news = false;
        self.status.serial += 1;
        Some(self.status.clone())
    }

    /// Waits for the decoders, at the end of a recording.
    pub fn finish(mut self) -> IsmStatus {
        // without a sender, each thread ends after the last block
        let none = || channel::bounded(0).0;
        self.remote.blocks = none();
        self.sensor.blocks = none();
        self.home.blocks = none();
        while let Ok(s) = self.remote.results.recv() {
            self.take_remote(s);
        }
        while let Ok(s) = self.sensor.results.recv() {
            self.take_sensor(s);
        }
        while let Ok(s) = self.home.results.recv() {
            self.take_home(s);
        }
        self.status
    }

    fn take_remote(&mut self, s: RemoteStatus) {
        self.status.remote = s;
        self.news = true;
    }
    fn take_sensor(&mut self, s: SensorStatus) {
        log(&mut self.status.heard, &s);
        self.status.sensor = s;
        self.news = true;
    }
    fn take_home(&mut self, s: HomeStatus) {
        self.status.home = s;
        self.news = true;
    }
}

fn same_sensor(a: &Sensor, b: &Sensor) -> bool {
    a.name == b.name && a.reading.id == b.reading.id && a.reading.channel == b.reading.channel
}

/// Adds the transmissions that are new in this snapshot.
fn log(heard: &mut VecDeque<Heard>, s: &SensorStatus) {
    // the list has the last heard first
    for x in s.sensors.iter().rev() {
        match heard.iter_mut().find(|h| same_sensor(&h.sensor, x)) {
            Some(h) if h.sensor.last == x.last => {}
            // a repeat, perhaps with values that the first part didn't have
            Some(h) if h.sensor.heard == x.heard => h.sensor = x.clone(),
            _ => heard.push_front(Heard { sensor: x.clone(), first: x.last }),
        }
    }
    // Tyre sensors are forgotten after a while: here too.
    heard.retain(|h| h.sensor.kind != Kind::Tyre || s.sensors.iter().any(|x| same_sensor(x, &h.sensor)));
    heard.truncate(KEEP);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    Home,
    Weather,
    Tyre,
    Remote,
    Unknown,
}

impl Group {
    pub const ALL: [Group; 5] = [Group::Home, Group::Weather, Group::Tyre, Group::Remote, Group::Unknown];
    pub fn name(self) -> &'static str {
        match self {
            Group::Home => "Smart home",
            Group::Weather => "Weather",
            Group::Tyre => "Tyres",
            Group::Remote => "Remotes",
            Group::Unknown => "Unknown",
        }
    }
}

/// What a row of the table is about.
#[derive(Clone, Copy)]
pub enum Item<'a> {
    Press(&'a Message),
    Sensor(&'a Sensor),
    Packet(&'a Packet),
    /// a smart home device with its counters
    Device(&'a Seen),
}

/// A device: its type, and what tells it from others of that type.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Id {
    pub type_name: &'static str,
    /// None: the signal doesn't say which one it is
    pub key: Option<String>,
}

impl Id {
    /// What the settings file knows a hidden device by.
    pub fn mark(&self) -> Option<u16> {
        self.key.as_deref().map(|k| mark(self.type_name, k))
    }
}

/// 16 bits of a checksum over type and number (FNV-1a, folded). It must stay the same in later versions,
/// or hidden devices come back.
fn mark(type_name: &str, key: &str) -> u16 {
    let h = type_name.bytes().chain([0]).chain(key.bytes()).fold(0xCBF2_9CE4_8422_2325u64, |h, b| (h ^ b as u64).wrapping_mul(0x100_0000_01B3));
    (h ^ h >> 16 ^ h >> 32 ^ h >> 48) as u16
}

#[derive(Clone)]
pub struct Row<'a> {
    pub group: Group,
    pub id: Id,
    /// the other side of a smart home packet
    pub other: Option<Id>,
    /// seconds of signal
    pub at: f64,
    /// transmissions
    pub count: u64,
    pub item: Item<'a>,
}

/// The setting of the switches in a remote without a number, where the button is known apart from them.
pub fn switches(m: &Message) -> Option<&str> {
    m.info.note.strip_prefix("switches ").filter(|_| m.info.serial.is_none() && !m.info.button.is_empty())
}

fn press_row(m: &Message) -> Row<'_> {
    let key = match m.info.serial {
        Some(n) => Some(format!("{n:X}")),
        // the switches inside are the same for all buttons
        None if m.known() && switches(m).is_some() => switches(m).map(String::from),
        // a new code at every press doesn't tell which remote it is
        None if m.rolling || !m.known() => None,
        None => Some(format!("{:X}/{}", m.info.same.unwrap_or(m.code), m.bits)),
    };
    Row {
        group: if m.known() { Group::Remote } else { Group::Unknown },
        id: Id { type_name: m.name, key },
        other: None,
        at: m.last,
        count: 1,
        item: Item::Press(m),
    }
}

fn sensor_row(s: &Sensor, count: u64) -> Row<'_> {
    let r = &s.reading;
    let key = (r.id.is_some() || r.channel.is_some()).then(|| format!("{:X}/{}", r.id.unwrap_or(0), r.channel.unwrap_or(0)));
    Row {
        group: if s.kind == Kind::Tyre { Group::Tyre } else { Group::Weather },
        id: Id { type_name: s.name, key },
        other: None,
        at: s.last,
        count,
        item: Item::Sensor(s),
    }
}

pub fn home_id(d: &home::Device) -> Id {
    Id { type_name: d.system.name(), key: Some(d.key()) }
}

pub fn packet_row(p: &Packet) -> Row<'_> {
    let id = |address| home_id(&home::Device { system: p.system, network: p.network, address });
    Row {
        group: Group::Home,
        id: p.from.map_or(Id { type_name: p.system.name(), key: None }, id),
        other: match p.to {
            To::One(a) => Some(id(a)),
            _ => None,
        },
        at: p.end,
        count: p.count as u64,
        item: Item::Packet(p),
    }
}

/// Remotes and sensors use the same kind of pulses, so the pulses of a sensor can also look like the code of a
/// remote, or like an unknown one. Then the sensor with its checksum is right. One with a short checksum only wins
/// from an unknown signal: better a remote too many in the table than one missing.
fn is_sensor(m: &Message, heard: &VecDeque<Heard>) -> bool {
    !m.info.sure_code()
        && heard.iter().any(|h| {
            let s = &h.sensor;
            (!m.known() || s.reading.check >= SURE_BITS) && (s.freq_hz - m.freq_hz).abs() < 100e3 && m.at < s.last + 0.3 && h.first < m.last + 0.3
        })
}

/// The presses to show, newest first.
fn presses(s: &IsmStatus) -> impl Iterator<Item = Row<'_>> {
    s.remote.messages.iter().filter(|m| (m.known() || s.now - m.last > WAIT_S) && !is_sensor(m, &s.heard)).map(press_row)
}

/// Every transmission, newest first.
pub fn messages(s: &IsmStatus) -> Vec<Row<'_>> {
    let mut rows: Vec<Row> = presses(s).chain(s.heard.iter().map(|h| sensor_row(&h.sensor, 1))).chain(s.home.packets.iter().map(packet_row)).collect();
    rows.sort_by(|a, b| b.at.total_cmp(&a.at));
    rows
}

/// One row per device, in an order that stays: by group, type and number.
pub fn devices(s: &IsmStatus) -> Vec<Row<'_>> {
    let mut remotes: BTreeMap<Id, Row> = BTreeMap::new();
    // newest first: the first one stays, the others are counted
    for r in presses(s) {
        remotes.entry(r.id.clone()).and_modify(|o| o.count += 1).or_insert(r);
    }
    let mut rows: Vec<Row> = remotes.into_values().collect();
    rows.extend(s.sensor.sensors.iter().map(|x| sensor_row(x, x.heard as u64)));
    rows.extend(s.home.devices.iter().filter_map(|d| {
        // those that were only spoken to have sent nothing
        let at = d.last?;
        Some(Row { group: Group::Home, id: home_id(&d.device), other: None, at, count: d.frames, item: Item::Device(d) })
    }));
    rows.sort_by(|a, b| (a.group, &a.id).cmp(&(b.group, &b.id)));
    rows
}

#[cfg(test)]
pub mod tests;
