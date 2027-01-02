//! The Zigbee band of the ISM tab: Philips Hue and other smart homes at 2.4 GHz, and Thread. Shows which devices talk, when and to
//! whom. Receive only; needs a HackRF.
//!
//! ```text
//!                     ┌▶ channel 11 ─▶ phy::Ddc ─▶ phy::Demod ─┐
//! engine ─▶ thread ───┼▶ channel 12 ─▶  ...                    ├▶ frame::parse ─▶ devices and packets ─▶ UI
//!                     ├▶ channel 13 ─▶  ...                    │                  (ZigbeeStatus)
//!                     └▶ channel 14 ─▶  ...                   ─┘
//! ```
//!
//! There are 16 channels, 5 MHz apart. Four fit in the 20 MHz of a HackRF, and are received at the same time. So
//! all are heard in four steps, or those around one channel without a break.
//!
//! **Privacy.** As in `crate::home`: the neighbours' homes are on these channels too. The mode shows the outside of a
//! message only: addresses, kind, length, strength. Never the contents, which are encrypted anyway. Nothing is
//! written to a file or to the log, except the names that the user gives. Tests use made-up addresses; keep real ones out
//! of the repository.

pub mod example;
pub mod frame;
pub mod makers;
pub mod phy;

use crate::dsp::C32;
use crate::home::ieee802154::Address;
pub use frame::{Class, Family};
use std::collections::{BTreeMap, VecDeque};

/// Samples a second from the HackRF.
pub const RATE: u32 = 20_000_000;
pub const CHANNELS: std::ops::RangeInclusive<u8> = 11..=26;
/// The channel setting for all channels in turn.
pub const ALL: u8 = 0;
/// Steps of that.
pub const STEPS: usize = 4;

/// Packets kept, newest first.
const KEEP: usize = 500;
/// A message that lamps pass on is the same one for this long, seconds.
const RELAY_S: f64 = 3.0;
/// A sender tries again after milliseconds if it wasn't confirmed.
const REPEAT_S: f64 = 0.5;
/// The confirmation follows the message after 192 µs; some are a little slower.
const ACK_S: f64 = 0.0015;
const MAX_DEVICES: usize = 500;

/// Can this source take in four channels at once?
pub fn reaches(kind: crate::settings::SourceKind) -> bool {
    matches!(kind, crate::settings::SourceKind::HackRf | crate::settings::SourceKind::File)
}

/// Middle of a channel, Hz.
pub fn freq(channel: u8) -> f64 {
    2405e6 + 5e6 * (channel as f64 - 11.0)
}

/// Where to tune the receiver: between two channels, as it has a carrier of its own in the middle.
pub fn tune(channel: u8, step: usize) -> u64 {
    let f = match channel {
        ALL => 2412.5e6 + 20e6 * (step % STEPS) as f64,
        26 => freq(25) + 2.5e6,
        c => freq(c) + 2.5e6,
    };
    f as u64
}

/// The channel nearest to a frequency.
pub fn nearest(f: u64) -> u8 {
    CHANNELS.min_by(|&a, &b| (freq(a) - f as f64).abs().total_cmp(&(freq(b) - f as f64).abs())).unwrap_or(11)
}

/// The channels that are received well at this tuning.
pub fn received(center: f64, rate: u32) -> impl Iterator<Item = u8> {
    CHANNELS.filter(move |&c| (freq(c) - center).abs() + phy::HALF_WIDTH < rate as f64 * 0.45)
}

/// A device: its network's number, and its own short or long address there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Device {
    pub network: u16,
    pub address: Address,
}

impl Device {
    pub fn address_text(&self) -> String {
        match self.address {
            Address::Short(n) => format!("{n:04X}"),
            Address::Long(n) => format!("{:08X}:{:08X}", n >> 32, n & 0xFFFF_FFFF),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum To {
    One(Address),
    /// everybody, or all of a kind, such as all that are awake
    All,
    Unknown,
}

#[derive(Clone, Debug)]
pub struct Packet {
    /// time of day
    pub clock: String,
    pub channel: u8,
    pub family: Family,
    pub class: Class,
    /// in words
    pub what: &'static str,
    pub network: u16,
    /// the first sender and the last receiver, if the message says so; else the next two
    pub from: Option<Address>,
    pub to: To,
    /// who was the first to be heard sending it, and to whom
    pub hop_from: Option<Address>,
    pub hop_to: To,
    /// who sent it last, and to whom: a confirmation that comes now is for them
    latest: (Option<Address>, To),
    /// others that passed it on
    pub relays: Vec<Address>,
    /// sent again, as no confirmation came
    pub repeats: u32,
    pub secure: bool,
    pub ack_wanted: bool,
    pub confirmed: bool,
    pub sequence: Option<u8>,
    /// the message's number in the network, the same at every hop
    pub number: Option<u8>,
    pub bytes: usize,
    pub start: f64,
    pub end: f64,
    /// seconds on the air, with repeats and those who passed it on
    pub airtime: f64,
    pub snr_db: f32,
    /// frequency error, Hz
    pub offset: f32,
    /// see [`phy::Frame::fit`]
    pub fit: f32,
}

/// What is known about one device.
#[derive(Clone, Debug)]
pub struct Seen {
    pub device: Device,
    pub channel: u8,
    pub family: Family,
    /// its long address, if it told
    pub long: Option<u64>,
    pub frames: u64,
    /// messages of its own
    pub messages: u64,
    /// those of others that it passed on
    pub relayed: u64,
    pub repeats: u64,
    /// frames that wanted a confirmation, and those that got one; repeats don't count again
    pub asked: u64,
    pub confirmed: u64,
    /// asks for waiting messages, as devices with a battery do
    pub polls: u64,
    pub poll_every: Option<f64>,
    /// greets its neighbours: a lamp or plug, which is always on
    pub router: bool,
    pub airtime: f64,
    /// of the last frame
    pub snr_db: f32,
    pub offset: f32,
    /// None: only heard of, as somebody's destination
    pub last: Option<f64>,
    pub called: Option<f64>,
    /// last question, and in which stretch of listening without a break
    last_poll: Option<(f64, u32)>,
}

impl Seen {
    pub fn maker(&self) -> Option<&'static str> {
        self.long.and_then(makers::maker)
    }
    /// What it probably is, from how it behaves.
    pub fn role(&self) -> &'static str {
        match self.device.address {
            _ if self.family == Family::GreenPower => "switch without battery",
            Address::Short(0) if self.family == Family::Zigbee => "centre of the network",
            _ if self.polls > 0 => "sleeps (battery)",
            _ if self.router || self.relayed > 0 => "always on, passes on",
            _ => "",
        }
    }
    /// Names in the settings file: by the long address, which never changes, and by the short one, for
    /// as long as the long one isn't known.
    pub fn keys(&self) -> [Option<String>; 2] {
        [self.long.map(|n| format!("{n:016X}")), Some(format!("{:04X}/{}", self.device.network, self.device.address_text()))]
    }
}

/// A network that was heard.
#[derive(Clone, Debug)]
pub struct Net {
    pub number: u16,
    pub channel: u8,
    pub family: Family,
    pub frames: u64,
    pub devices: usize,
    /// the maker of most of its devices, if known
    pub maker: Option<&'static str>,
    /// takes new devices now; known only if somebody asked for networks
    pub open: Option<bool>,
    /// of the strongest device
    pub snr_db: f32,
    pub last: f64,
}

/// One radio channel.
#[derive(Clone, Debug, Default)]
pub struct Channel {
    pub number: u8,
    /// being received now?
    pub now: bool,
    /// seconds listened to
    pub seconds: f64,
    pub noise_db: f32,
    pub frames: u64,
    /// started like a frame, but the checksum was wrong
    pub broken: u64,
    /// seconds with good frames
    pub airtime: f64,
    /// seconds with anything above the noise, which is mostly Wi-Fi
    pub busy: f64,
}

/// Engine → UI snapshot.
#[derive(Clone, Debug, Default)]
pub struct ZigbeeStatus {
    pub serial: u64,
    /// false: the sample rate isn't a multiple of 4 MHz
    pub rate_ok: bool,
    pub center: f64,
    pub channels: Vec<Channel>,
    pub networks: Vec<Net>,
    /// sorted by network and address
    pub devices: Vec<Seen>,
    /// newest first
    pub packets: VecDeque<Packet>,
    pub received: u64,
    /// seconds of signal
    pub now: f64,
    /// blocks that were left out because the decoder was behind
    pub dropped: u64,
    /// decoding time as a share of real time
    pub load: f32,
}

/// A channel's receiver, as long as the tuning stays the same.
struct Listener {
    channel: u8,
    ddc: phy::Ddc,
    demod: phy::Demod,
    /// counted so far
    counted: (u64, u64, u64),
}

/// The whole decoder.
pub struct Decoder {
    tuning: (u32, f64),
    listeners: Vec<Listener>,
    /// when the present tuning began, and how many there were
    since: f64,
    stretch: u32,
    beacons: BTreeMap<u16, (Family, bool)>,
    status: ZigbeeStatus,
    published: f64,
    news: bool,
}

impl Default for Decoder {
    fn default() -> Self {
        let channels = CHANNELS.map(|number| Channel { number, ..Default::default() }).collect();
        Self {
            tuning: (0, 0.0),
            listeners: Vec::new(),
            since: 0.0,
            stretch: 0,
            beacons: BTreeMap::new(),
            status: ZigbeeStatus { rate_ok: true, channels, ..Default::default() },
            published: 0.0,
            news: false,
        }
    }
}

impl Decoder {
    /// What comes next doesn't follow on from what was there.
    pub fn gap(&mut self) {
        self.tuning = (0, 0.0);
    }

    fn retune(&mut self, rate: u32, center: f64) {
        self.tuning = (rate, center);
        self.since = self.status.now;
        self.stretch += 1;
        self.status.center = center;
        self.listeners = received(center, rate)
            .filter_map(|channel| {
                let ddc = phy::Ddc::new(rate as f64, freq(channel) - center)?;
                Some(Listener { channel, ddc, demod: phy::Demod::new(), counted: (0, 0, 0) })
            })
            .collect();
        self.status.rate_ok = phy::Ddc::new(rate as f64, 0.0).is_some();
        for c in &mut self.status.channels {
            c.now = self.listeners.iter().any(|l| l.channel == c.number);
        }
    }

    /// Decodes a block received at `center`. Returns a snapshot when there is news, a few times a second.
    pub fn process(&mut self, iq: &[C32], rate: u32, center: f64) -> Option<ZigbeeStatus> {
        if self.tuning != (rate, center) {
            self.retune(rate, center);
        }
        let since = self.since;
        // (each on a thread of its own: together they take about one core)
        let mut found: Vec<(u8, phy::Frame)> = std::thread::scope(|s| {
            let work: Vec<_> = self
                .listeners
                .iter_mut()
                .map(|l| {
                    s.spawn(move || {
                        let (mut z, mut frames) = (Vec::new(), Vec::new());
                        l.ddc.process(iq, &mut z);
                        l.demod.process(&z, &mut frames);
                        frames.into_iter().map(|f| (l.channel, f)).collect::<Vec<_>>()
                    })
                })
                .collect();
            work.into_iter().flat_map(|w| w.join().unwrap_or_default()).collect()
        });
        let seconds = iq.len() as f64 / rate as f64;
        self.status.now += seconds;
        for l in &mut self.listeners {
            let c = &mut self.status.channels[(l.channel - 11) as usize];
            let now = (l.demod.seen, l.demod.busy, l.demod.broken);
            c.seconds += seconds;
            c.noise_db = l.demod.noise_db();
            c.busy += (now.1 - l.counted.1) as f64 * phy::SYMBOL_S;
            c.broken += now.2 - l.counted.2;
            l.counted = now;
        }
        found.sort_by(|a, b| a.1.start.total_cmp(&b.1.start));
        for (channel, mut f) in found {
            f.start += since;
            f.end += since;
            if f.crc_ok {
                self.frame(channel, &f);
            }
        }
        let wait = if self.news { 0.2 } else { 0.5 };
        if self.status.now - self.published < wait {
            return None;
        }
        Some(self.snapshot())
    }

    pub fn snapshot(&mut self) -> ZigbeeStatus {
        self.published = self.status.now;
        self.news = false;
        self.status.serial += 1;
        self.status.networks = self.networks();
        self.status.clone()
    }

    fn networks(&self) -> Vec<Net> {
        let mut all: BTreeMap<u16, Net> = BTreeMap::new();
        for d in self.status.devices.iter().filter(|d| d.device.network != 0xFFFF) {
            let number = d.device.network;
            let n = all.entry(number).or_insert_with(|| Net {
                number,
                channel: d.channel,
                family: Family::Other,
                frames: 0,
                devices: 0,
                maker: None,
                open: None,
                snr_db: f32::MIN,
                last: 0.0,
            });
            n.frames += d.frames;
            n.devices += 1;
            n.family = n.family.min(d.family);
            if let Some(last) = d.last {
                n.snr_db = n.snr_db.max(d.snr_db);
                if last >= n.last {
                    (n.last, n.channel) = (last, d.channel);
                }
            }
        }
        for n in all.values_mut() {
            let mut makers: BTreeMap<&str, usize> = BTreeMap::new();
            for m in self.status.devices.iter().filter(|d| d.device.network == n.number).filter_map(Seen::maker) {
                *makers.entry(m).or_default() += 1;
            }
            n.maker = makers.into_iter().max_by_key(|m| m.1).map(|m| m.0);
            n.open = self.beacons.get(&n.number).map(|b| b.1);
        }
        let mut all: Vec<Net> = all.into_values().filter(|n| n.frames > 0).collect();
        all.sort_by_key(|n| std::cmp::Reverse(n.frames));
        all
    }

    fn frame(&mut self, channel: u8, f: &phy::Frame) {
        let Some(h) = frame::parse(&f.bytes[..f.bytes.len() - 2]) else { return };
        let st = &mut self.status;
        self.news = true;
        st.received += 1;
        let airtime = f.end - f.start;
        let c = &mut st.channels[(channel - 11) as usize];
        c.frames += 1;
        c.airtime += airtime;

        let to = |a: Option<Address>| match a {
            None => To::Unknown,
            Some(Address::Short(0xFFF8..)) => To::All,
            Some(a) => To::One(a),
        };
        let network = h.mac.network.unwrap_or(0xFFFF);
        let mut p = Packet {
            clock: String::new(),
            channel,
            family: h.family,
            class: h.class,
            what: h.what,
            network,
            from: h.network.map(|n| Address::Short(n.from)).or(h.mac.from),
            to: to(h.network.map(|n| Address::Short(n.to)).or(h.mac.to)),
            hop_from: h.mac.from,
            hop_to: to(h.mac.to),
            latest: (h.mac.from, to(h.mac.to)),
            relays: Vec::new(),
            repeats: 0,
            secure: h.secure,
            ack_wanted: h.mac.ack_wanted,
            confirmed: false,
            sequence: h.mac.sequence,
            number: h.network.map(|n| n.sequence),
            bytes: f.bytes.len(),
            start: f.start,
            end: f.end,
            airtime,
            snr_db: f.snr_db,
            offset: f.offset,
            fit: f.fit,
        };
        if let Some(b) = h.beacon {
            self.beacons.insert(network, (h.family, b.open));
        }

        // ---- a confirmation says nothing but a number: it belongs to the message right before it
        let mut confirms = None;
        if h.class == Class::Confirmation {
            let message = st.packets.iter_mut().take(20).find(|o| {
                o.channel == channel && o.ack_wanted && o.sequence == p.sequence && (-1e-4..ACK_S).contains(&(p.start - o.end))
            });
            if let Some(o) = message {
                (p.network, p.family) = (o.network, o.family);
                let (sender, receiver) = o.latest;
                if let To::One(a) = receiver {
                    (p.from, p.hop_from) = (Some(a), Some(a));
                }
                p.to = sender.map_or(To::Unknown, To::One);
                p.hop_to = p.to;
                if !o.confirmed {
                    confirms = sender;
                }
                o.confirmed = true;
            }
        } else if p.family == Family::Other {
            // a question or a newcomer doesn't tell the kind of network; others there did
            let known = st.devices.iter().find(|d| d.device.network == network && d.family != Family::Other).map(|d| d.family);
            p.family = known.or(self.beacons.get(&network).map(|b| b.0)).unwrap_or(Family::Other);
        }
        let network = p.network;

        // ---- sent before, by the same one or by another on its way?
        let mut repeated = false;
        let mut relayed = h.network.is_some() && p.hop_from != p.from;
        let mut merged = false;
        if h.class != Class::Confirmation {
            let same = st.packets.iter_mut().take(60).find(|o| {
                let base = o.channel == channel && o.network == network && o.class == p.class && o.from == p.from && o.to == p.to;
                let again = o.latest.0 == p.hop_from && o.sequence == p.sequence && p.sequence.is_some() && p.start - o.end < REPEAT_S;
                let onward = p.number.is_some() && o.number == p.number && p.start - o.end < RELAY_S;
                base && o.what == p.what && (again || onward)
            });
            if let Some(o) = same {
                merged = true;
                if o.hop_from == p.hop_from || p.hop_from.is_some_and(|a| o.relays.contains(&a)) {
                    repeated = true;
                    o.repeats += 1;
                } else if let Some(a) = p.hop_from {
                    relayed = true;
                    o.relays.push(a);
                }
                (o.sequence, o.ack_wanted, o.latest) = (p.sequence, p.ack_wanted, p.latest);
                // it counts as confirmed when the last step was
                o.confirmed &= repeated;
                (o.end, o.airtime) = (p.end, o.airtime + airtime);
            }
        }

        // ---- devices
        if let Some(d) = confirms.and_then(|address| entry(&mut st.devices, Device { network, address }, channel)) {
            d.confirmed += 1;
        }
        if let Some(d) = p.hop_from.and_then(|address| entry(&mut st.devices, Device { network, address }, channel)) {
            d.channel = channel;
            d.frames += 1;
            d.airtime += airtime;
            (d.snr_db, d.offset, d.last) = (f.snr_db, f.offset, Some(f.end));
            if p.family != Family::Other {
                d.family = p.family;
            }
            d.long = h.hop_long.filter(|_| h.class != Class::Confirmation).or(d.long);
            d.repeats += repeated as u64;
            d.asked += (p.ack_wanted && !repeated) as u64;
            if h.class == Class::Message && !repeated {
                if relayed { d.relayed += 1 } else { d.messages += 1 }
            }
            d.router |= p.what == "Hello, neighbours";
            if p.what == "Anything for me?" && !repeated {
                d.polls += 1;
                if let Some((t, s)) = d.last_poll
                    && s == self.stretch
                {
                    let gap = f.start - t;
                    d.poll_every = Some(d.poll_every.map_or(gap, |e| if gap < e * 0.5 || gap > e * 2.0 { gap } else { e * 0.8 + gap * 0.2 }));
                }
                d.last_poll = Some((f.start, self.stretch));
            }
        }
        for (a, long) in [(p.from, h.network.and_then(|n| n.from_long)), (if let To::One(a) = p.to { Some(a) } else { None }, h.network.and_then(|n| n.to_long))] {
            if let Some(d) = a.and_then(|address| entry(&mut st.devices, Device { network, address }, channel)) {
                d.long = long.or(d.long);
                if p.family != Family::Other && d.family == Family::Other {
                    d.family = p.family;
                }
                if p.from != Some(d.device.address) {
                    d.called = Some(p.end);
                }
            }
        }
        if merged {
            return;
        }
        p.clock = chrono::Local::now().format("%H:%M:%S").to_string();
        st.packets.push_front(p);
        st.packets.truncate(KEEP);
    }
}

/// The device's entry, made if needed. None when the list is full.
fn entry(list: &mut Vec<Seen>, device: Device, channel: u8) -> Option<&mut Seen> {
    let i = match list.binary_search_by(|d| d.device.cmp(&device)) {
        Ok(i) => i,
        Err(_) if list.len() >= MAX_DEVICES => return None,
        Err(i) => {
            let new = Seen {
                device,
                channel,
                family: Family::Other,
                long: None,
                frames: 0,
                messages: 0,
                relayed: 0,
                repeats: 0,
                asked: 0,
                confirmed: 0,
                polls: 0,
                poll_every: None,
                router: false,
                airtime: 0.0,
                snr_db: 0.0,
                offset: 0.0,
                last: None,
                called: None,
                last_poll: None,
            };
            list.insert(i, new);
            i
        }
    };
    Some(&mut list[i])
}

// ---------------------------------------------------------------- beside the engine

struct Block {
    samples: Vec<C32>,
    rate: u32,
    center: f64,
    jumped: bool,
}

/// The decoder on a thread of its own, so that the spectrum goes on when it has much to do. Owned by the
/// engine thread while the mode is on.
pub struct Receiver {
    blocks: crossbeam_channel::Sender<Block>,
    results: crossbeam_channel::Receiver<ZigbeeStatus>,
    dropped: std::sync::Arc<std::sync::atomic::AtomicU64>,
    lost: bool,
}

impl Receiver {
    pub fn new() -> Self {
        let (blocks, todo) = crossbeam_channel::bounded::<Block>(32);
        let (done, results) = crossbeam_channel::unbounded();
        let dropped = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let lost = dropped.clone();
        // it ends when `blocks` is dropped
        std::thread::spawn(move || {
            let mut d = Decoder::default();
            let (mut busy, mut signal) = (0.0f64, 0.0f64);
            for b in todo {
                let t = std::time::Instant::now();
                if b.jumped {
                    d.gap();
                }
                let s = d.process(&b.samples, b.rate, b.center);
                busy += t.elapsed().as_secs_f64();
                signal += b.samples.len() as f64 / b.rate as f64;
                if let Some(mut s) = s {
                    s.dropped = lost.load(std::sync::atomic::Ordering::Relaxed);
                    s.load = (busy / signal.max(1e-6)) as f32;
                    // the last seconds count most
                    (busy, signal) = (busy * 0.7, signal * 0.7);
                    if done.send(s).is_err() {
                        break;
                    }
                }
            }
        });
        Self { blocks, results, dropped, lost: false }
    }

    /// Hands over a block; returns the newest snapshot, if there is one. `wait`: a recording may be played
    /// slower, but nothing of it should get lost.
    pub fn process(&mut self, samples: Vec<C32>, rate: u32, center: f64, jumped: bool, wait: bool) -> Option<ZigbeeStatus> {
        let b = Block { samples, rate, center, jumped: jumped || self.lost };
        self.lost = if wait { self.blocks.send(b).is_err() } else { self.blocks.try_send(b).is_err() };
        if self.lost {
            self.dropped.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        }
        self.results.try_iter().last()
    }
}

#[cfg(test)]
pub mod tests;
