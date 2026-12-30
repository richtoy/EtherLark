//! HOME mode: smart home radio around 868 MHz. Shows which devices talk, when and to whom.
//!
//! ```text
//! engine thread: IQ ─┬▶ 868.33 MHz ─▶ tado  ─┐
//!                    ├▶ 868.40 MHz ─▶ zwave ─┼▶ devices and packets ──▶ HomeStatus ──▶ UI
//!                    └▶ 869.85 MHz ─▶ zwave ─┘
//! ```
//!
//! All three channels are received at the same time, as they fit in the 2.4 MHz of an RTL-SDR.
//! [`link`] turns the signal into checked frames; [`zwave`], [`tado`] and [`ieee802154`] know what
//! the frames mean.
//!
//! **Privacy.** Other people's homes are on these channels too. The mode shows the outside of a
//! message only: addresses, kind, length, strength. Never the contents, also where they aren't
//! encrypted. Nothing is written to a file or to the log. Tests use made-up addresses; keep real
//! ones out of the repository.

pub mod ieee802154;
pub mod link;
pub mod tado;
pub mod zwave;

use crate::dsp::C32;
use ieee802154::Address;
use link::{Frame, Link};
use std::collections::VecDeque;

/// Middle of the channels, where the receiver is tuned to. No channel is near it, so the spike that
/// receivers have at their own frequency does no harm.
pub const FREQ: u64 = 869_090_000;
/// Name, frequency and half the width, Hz.
pub const CHANNELS: [(&str, f64, f64); 3] = [
    ("Tado", tado::FREQ, 45e3),
    ("Z-Wave", zwave::FREQ_SLOW, 45e3),
    ("Z-Wave fast", zwave::FREQ_FAST, 80e3),
];

/// Packets kept, newest first.
const KEEP: usize = 400;
/// Equal packets that follow each other within this time are one line, seconds.
const TOGETHER_S: f64 = 0.15;
/// A sender repeats a message that wasn't confirmed within this time, seconds.
const REPEAT_S: f64 = 3.0;
/// Devices kept.
const MAX_DEVICES: usize = 500;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum System {
    Tado,
    ZWave,
}

impl System {
    pub fn name(self) -> &'static str {
        match self {
            System::Tado => "Tado",
            System::ZWave => "Z-Wave",
        }
    }
}

/// Where a device lives: its system, its network and its number there.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Device {
    pub system: System,
    /// Z-Wave: the home ID. Tado: always 0, see [`tado`]
    pub network: u32,
    pub address: Address,
}

impl Device {
    /// Name in the settings file.
    pub fn key(&self) -> String {
        format!("{}/{:X}/{}", self.system.name(), self.network, self.address_text())
    }
    /// As the makers print it: Z-Wave counts its nodes, the others use hexadecimal numbers.
    pub fn address_text(&self) -> String {
        match self.address {
            Address::Short(n) if self.system == System::ZWave => format!("node {n}"),
            Address::Short(n) => format!("{n:04X}"),
            Address::Long(n) => format!("{:08X}:{:08X}", n >> 32, n & 0xFFFF_FFFF),
        }
    }
    pub fn network_text(&self) -> String {
        match self.system {
            System::ZWave => format!("home ID {:08X}", self.network),
            System::Tado => "all in range".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum To {
    One(Address),
    Several,
    All,
    /// the frame doesn't say
    Unknown,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Message,
    Confirmation,
    WakeUp,
}

#[derive(Clone, Debug)]
pub struct Packet {
    /// time of day
    pub clock: String,
    pub system: System,
    pub network: u32,
    pub from: Option<Address>,
    pub to: To,
    /// Z-Wave: nodes that pass it on
    pub via: Vec<u8>,
    pub class: Class,
    /// in words
    pub kind: &'static str,
    pub secure: bool,
    pub ack_wanted: bool,
    pub confirmed: bool,
    /// sent before, but not confirmed
    pub repeat: bool,
    pub sequence: Option<u8>,
    pub bytes: usize,
    /// kbit/s
    pub speed: f32,
    /// the sender said how often it listens, seconds
    pub listens: Option<f64>,
    /// frames in a row
    pub count: u32,
    /// begin of the first and end of the last, seconds of signal
    pub start: f64,
    pub end: f64,
    /// seconds on the air, without the pauses in a row
    pub airtime: f64,
    pub snr_db: f32,
    pub freq: f64,
    pub deviation: f32,
    /// the first bytes as received, for finding out how a frame is built; only `--headers` shows them
    pub head: Vec<u8>,
}

impl Packet {
    /// Frequency its channel should have.
    pub fn nominal(&self) -> f64 {
        match self.system {
            System::Tado => tado::FREQ,
            System::ZWave if self.speed > 90.0 => zwave::FREQ_FAST,
            System::ZWave if self.speed < 10.0 => zwave::FREQ_SLOW + 20e3,
            System::ZWave => zwave::FREQ_SLOW,
        }
    }
}

/// What is known about one device.
#[derive(Clone, Debug)]
pub struct Seen {
    pub device: Device,
    pub frames: u64,
    pub messages: u64,
    pub repeats: u64,
    /// messages that wanted a confirmation, and those that got one; repeats don't count again
    pub asked: u64,
    pub confirmed: u64,
    /// seconds on the air
    pub airtime: f64,
    /// of the last frame
    pub snr_db: f32,
    /// None: only heard of, as somebody's destination
    pub last: Option<f64>,
    /// last time it was spoken to
    pub called: Option<f64>,
    /// sleeps, and listens this often, seconds
    pub listens: Option<f64>,
}

/// One radio channel.
#[derive(Clone, Debug, Default)]
pub struct Channel {
    pub name: &'static str,
    pub freq: f64,
    pub in_band: bool,
    pub level_db: f32,
    pub noise_db: f32,
    pub frames: u64,
    /// frames with a wrong checksum
    pub broken: u64,
    /// seconds with frames on the air
    pub airtime: f64,
}

/// Engine → UI snapshot.
#[derive(Clone, Debug, Default)]
pub struct HomeStatus {
    pub serial: u64,
    pub channels: Vec<Channel>,
    /// sorted by system, network and address
    pub devices: Vec<Seen>,
    /// newest first
    pub packets: VecDeque<Packet>,
    pub received: u64,
    /// seconds of signal
    pub now: f64,
}

/// The whole decoder. Owned by the engine thread while the mode is on.
pub struct Receiver {
    rate: u32,
    links: Vec<Link>,
    status: HomeStatus,
    /// last frame of a Z-Wave network that was heard only once
    unsure: Option<(u32, Frame)>,
    published: f64,
}

impl Receiver {
    pub fn new(rate: u32) -> Self {
        let r = rate as f64;
        let formats = [tado::format(), zwave::slow(), zwave::fast()];
        let links = CHANNELS.into_iter().zip(formats).map(|((_, f, half), list)| Link::new(r, f, half, list)).collect();
        let channels = CHANNELS.into_iter().map(|(name, freq, _)| Channel { name, freq, ..Default::default() }).collect();
        Self { rate, links, status: HomeStatus { channels, ..Default::default() }, unsure: None, published: 0.0 }
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Decodes a block received at `center`. Returns a snapshot when there is news, at most ten
    /// times a second, and twice a second for the levels.
    pub fn process(&mut self, iq: &[C32], center: f64) -> Option<HomeStatus> {
        let mut frames = Vec::new();
        for (k, (l, c)) in self.links.iter_mut().zip(&mut self.status.channels).enumerate() {
            // the outer 5 % of the band is where the receiver's own filter falls off
            c.in_band = (l.freq - center).abs() + 50e3 < self.rate as f64 * 0.475;
            if c.in_band {
                let mut list = Vec::new();
                l.process(iq, center, &mut list);
                frames.extend(list.into_iter().map(|f| (k, f)));
                c.level_db = l.level_db();
                c.noise_db = l.noise_db();
                c.broken = l.broken;
                self.status.now = l.now();
            }
        }
        frames.sort_by(|a, b| a.1.start.total_cmp(&b.1.start));
        for (k, f) in frames {
            self.frame(k, f);
        }
        let st = &mut self.status;
        let wait = if st.packets.front().is_some_and(|p| p.end > self.published - 0.1) { 0.1 } else { 0.5 };
        if st.now - self.published < wait {
            return None;
        }
        self.published = st.now;
        st.serial += 1;
        Some(st.clone())
    }

    fn frame(&mut self, link: usize, f: Frame) {
        let p = match link {
            0 => tado_packet(&f),
            _ => {
                let fast = link == 2;
                // The checksum of the slow speeds is one byte: noise passes it now and then. So a
                // network counts from its second frame on, which is soon, as everything is confirmed.
                let home = u32::from_be_bytes([f.bytes[0], f.bytes[1], f.bytes[2], f.bytes[3]]);
                let known = |d: &Seen| d.device.system == System::ZWave && d.device.network == home;
                if !self.status.devices.iter().any(known) {
                    let first = self.unsure.take().filter(|u| u.0 == home);
                    if first.is_none() && !fast {
                        self.unsure = Some((home, f));
                        return;
                    }
                    if let Some(p) = first.and_then(|(_, f)| zwave_packet(&f, false)) {
                        self.add(1, p);
                    }
                }
                zwave_packet(&f, fast)
            }
        };
        if let Some(p) = p {
            self.add(link, p);
        }
    }

    fn add(&mut self, link: usize, mut p: Packet) {
        let st = &mut self.status;
        let airtime = p.airtime;
        st.received += 1;
        st.channels[link].frames += 1;
        st.channels[link].airtime += airtime;

        // ---- Tado: whose are the short addresses in the wake-up calls?
        if p.system == System::Tado {
            let long = |a: Address| match a {
                Address::Long(n) => Some(n),
                _ => None,
            };
            if let To::One(Address::Short(short)) = p.to {
                let known = st.devices.iter().filter(|d| d.device.system == System::Tado).filter_map(|d| long(d.device.address));
                if let Some(n) = { known }.find(|&n| tado::is_short_for(short, n)) {
                    p.to = To::One(Address::Long(n));
                }
            }
            // In a message to all, the first bytes of the sender's address stay scrambled: known
            // devices are found by the rest.
            if let (Some(Address::Long(n)), To::All) = (p.from, p.to) {
                let mut known = st.devices.iter().filter(|d| d.device.system == System::Tado).filter_map(|d| long(d.device.address));
                p.from = known.find(|&k| tado::low_part(k) == tado::low_part(n)).map(Address::Long);
                for o in st.packets.iter_mut().take(3) {
                    if o.class == Class::WakeUp && o.to == To::All && o.from.is_none() && o.sequence == p.sequence {
                        o.from = p.from;
                    }
                }
            }
            // the call comes before the first message: complete it afterwards
            if let (To::One(Address::Long(n)), Class::Message) = (p.to, p.class) {
                let same = |a: Address| matches!(a, Address::Short(s) if tado::is_short_for(s, n));
                st.devices.retain(|d| !(d.device.system == System::Tado && same(d.device.address)));
                let mut slept = 0.0;
                for o in st.packets.iter_mut().filter(|o| o.system == System::Tado && o.class == Class::WakeUp) {
                    if matches!(o.to, To::One(a) if same(a)) {
                        o.to = p.to;
                    }
                    // it doesn't name its sender, but the message has the same number
                    if o.from.is_none() && o.to == p.to && o.sequence == p.sequence && p.start - o.end < 0.5 {
                        o.from = p.from;
                        slept = o.airtime;
                    }
                }
                if let Some(d) = p.from.and_then(|a| entry(&mut st.devices, Device { system: p.system, network: p.network, address: a })) {
                    d.airtime += slept;
                }
            }
        }

        // ---- how it relates to the packets before it
        let recent = |o: &Packet, s: f64| o.system == p.system && p.start - o.end < s;
        let mut confirms = None;
        if p.class == Class::Confirmation {
            // confirms the last message to its sender; a short confirmation has only the sequence number
            let i = st.packets.iter().take(20).position(|o| {
                recent(o, 0.5)
                    && (p.from.is_none() || o.network == p.network)
                    && o.class == Class::Message
                    && o.ack_wanted
                    && o.sequence == p.sequence
                    && p.from.is_none_or(|a| o.to == To::One(a))
            });
            // of a message that was sent several times, one confirmation counts
            let counted = i.is_some_and(|i| st.packets.iter().take(40).any(|o| o.confirmed && same_message(o, &st.packets[i])));
            if let Some(o) = i.map(|i| &mut st.packets[i]) {
                if !o.confirmed && !counted {
                    confirms = o.from;
                }
                o.confirmed = true;
                if let (None, To::One(a)) = (p.from, o.to) {
                    p.network = o.network;
                    p.from = Some(a);
                    p.to = o.from.map_or(To::Unknown, To::One);
                }
            }
        } else if p.class == Class::Message && p.sequence.is_some() {
            p.repeat = st.packets.iter().take(40).any(|o| {
                recent(o, REPEAT_S) && same_message(o, &p)
            });
        }

        // ---- devices
        let device = |address| Device { system: p.system, network: p.network, address };
        if let Some(a) = confirms {
            if let Some(d) = entry(&mut st.devices, device(a)) {
                d.confirmed += 1;
            }
        }
        if let Some(d) = p.from.and_then(|a| entry(&mut st.devices, device(a))) {
            d.frames += 1;
            d.airtime += airtime;
            d.snr_db = p.snr_db;
            d.last = Some(p.end);
            d.listens = p.listens.or(d.listens);
            if p.class == Class::Message {
                d.messages += 1;
                d.repeats += p.repeat as u64;
                d.asked += (p.ack_wanted && !p.repeat) as u64;
            }
        }
        if let To::One(a) = p.to {
            if let Some(d) = entry(&mut st.devices, device(a)) {
                d.called = Some(p.end);
            }
        }

        // ---- the list: a row of wake-up frames is one line
        if let Some(o) = st.packets.front_mut() {
            if p.class == Class::WakeUp && o.class == Class::WakeUp && recent_same(o, &p) {
                o.count += 1;
                o.end = p.end;
                o.airtime += airtime;
                o.snr_db = p.snr_db;
                return;
            }
        }
        p.clock = chrono::Local::now().format("%H:%M:%S").to_string();
        st.packets.push_front(p);
        st.packets.truncate(KEEP);
    }
}

/// The same message, sent once more?
fn same_message(o: &Packet, p: &Packet) -> bool {
    let key = |p: &Packet| (p.system, p.network, p.class, p.from, p.to, p.sequence, p.bytes, p.kind);
    key(o) == key(p)
}

fn recent_same(o: &Packet, p: &Packet) -> bool {
    p.start - o.end < TOGETHER_S && (o.system, o.network, o.to, o.sequence) == (p.system, p.network, p.to, p.sequence)
}

/// The device's entry, made if needed. None when the list is full.
fn entry(list: &mut Vec<Seen>, device: Device) -> Option<&mut Seen> {
    let i = match list.binary_search_by(|d| d.device.cmp(&device)) {
        Ok(i) => i,
        Err(_) if list.len() >= MAX_DEVICES => return None,
        Err(i) => {
            list.insert(
                i,
                Seen {
                    device,
                    frames: 0,
                    messages: 0,
                    repeats: 0,
                    asked: 0,
                    confirmed: 0,
                    airtime: 0.0,
                    snr_db: 0.0,
                    last: None,
                    called: None,
                    listens: None,
                },
            );
            i
        }
    };
    Some(&mut list[i])
}

/// What all packets take from the frame.
fn packet(f: &Frame, system: System, speed: f32) -> Packet {
    Packet {
        clock: String::new(),
        system,
        network: 0,
        from: None,
        to: To::Unknown,
        via: Vec::new(),
        class: Class::Message,
        kind: "",
        secure: false,
        ack_wanted: false,
        confirmed: false,
        repeat: false,
        sequence: None,
        bytes: f.bytes.len(),
        speed,
        listens: None,
        count: 1,
        start: f.start,
        end: f.end,
        airtime: f.end - f.start,
        snr_db: f.snr_db,
        freq: f.freq,
        deviation: f.deviation,
        head: f.bytes.iter().take(24).copied().collect(),
    }
}

fn tado_packet(f: &Frame) -> Option<Packet> {
    use ieee802154::Kind;
    let h = tado::parse(&f.bytes)?;
    let (class, kind) = match h.kind {
        Kind::Beacon => (Class::Message, "Beacon"),
        Kind::Data => (Class::Message, "Message"),
        Kind::Ack => (Class::Confirmation, "Confirmation"),
        Kind::Command => (Class::Message, "Network management"),
        Kind::WakeUp => (Class::WakeUp, "Wake-up call"),
    };
    Some(Packet {
        from: h.from,
        to: match h.to {
            None => To::Unknown,
            Some(a) if a.is_broadcast() => To::All,
            Some(a) => To::One(a),
        },
        class,
        kind,
        secure: h.secure,
        ack_wanted: h.ack_wanted,
        sequence: h.sequence,
        listens: h.listens,
        ..packet(f, System::Tado, 50.0)
    })
}

fn zwave_packet(f: &Frame, fast: bool) -> Option<Packet> {
    use zwave::Kind;
    let h = zwave::parse(&f.bytes, if fast { 2 } else { 1 })?;
    let node = |n: u8| Address::Short(n as u16);
    Some(Packet {
        network: h.home,
        from: Some(node(h.from)),
        to: match h.to {
            None => To::Several,
            Some(255) => To::All,
            Some(n) => To::One(node(n)),
        },
        via: h.via,
        class: if h.kind == Kind::Ack { Class::Confirmation } else { Class::Message },
        kind: match h.kind {
            Kind::Ack => "Confirmation",
            Kind::Explore => "Looking for a route",
            _ => h.class.map_or("Empty message", zwave::class_name),
        },
        secure: h.class.is_some_and(zwave::is_secure),
        ack_wanted: h.ack_wanted,
        sequence: Some(h.sequence),
        ..packet(f, System::ZWave, if fast { 100.0 } else if f.format == 0 { 9.6 } else { 40.0 })
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::adsb::demod::tests::Rng;
    use link::symbols;

    /// One transmission: when, where, and what.
    pub struct Burst {
        pub at: f64,
        pub freq: f64,
        pub deviation: f64,
        pub baud: f64,
        pub symbols: Vec<i8>,
        pub amp: f64,
    }

    impl Burst {
        pub fn tado(at: f64, frame: &[u8]) -> Self {
            let mut b = vec![frame.len() as u8];
            b.extend(frame);
            let c = link::crc16(&b, 0x8005, 0xFFFF);
            let mut all = vec![0xAA, 0xAA, 0xAA, 0xAA, 0xD3, 0x91, 0xD3, 0x91];
            all.extend(b);
            all.extend(c.to_be_bytes());
            Self { at, freq: tado::FREQ, deviation: 25e3, baud: 50e3, symbols: symbols(&all, false), amp: 1.0 }
        }
        /// `speed`: 0 = 9.6, 1 = 40, 2 = 100 kbit/s
        pub fn zwave(at: f64, frame: &[u8], speed: usize) -> Self {
            let mut all = vec![0x55; [10, 10, 40][speed]];
            all.push(0xF0);
            all.extend(frame);
            Self {
                at,
                freq: [zwave::FREQ_SLOW + 20e3, zwave::FREQ_SLOW, zwave::FREQ_FAST][speed],
                deviation: [20e3, 20e3, 29e3][speed],
                baud: [19.2e3, 40e3, 100e3][speed],
                symbols: symbols(&all, speed == 0),
                amp: 1.0,
            }
        }
        pub fn seconds(&self) -> f64 {
            self.symbols.len() as f64 / self.baud
        }
    }

    /// The signal of a receiver tuned to [`FREQ`]. SNR in 100 kHz, for an amplitude of 1.
    pub fn transmit(bursts: &[Burst], rate: f64, seconds: f64, snr_db: f64, seed: u64) -> Vec<C32> {
        let mut rng = Rng(seed);
        let sigma = (10f64.powf(-snr_db / 10.0) * rate / 100e3 / 2.0).sqrt();
        let mut out: Vec<C32> =
            (0..(rate * seconds) as usize).map(|_| C32::new((sigma * rng.gauss()) as f32, (sigma * rng.gauss()) as f32)).collect();
        for b in bursts {
            let (mut phase, mut f) = (0.0f64, 0.0);
            // rounded edges, as from the Gaussian filter of the fast speed
            let k = 1.0 - (-std::f64::consts::TAU * b.baud * 0.6 / rate).exp();
            let first = (b.at * rate).ceil() as usize;
            for (i, x) in out.iter_mut().enumerate().skip(first) {
                let s = (i as f64 / rate - b.at) * b.baud;
                // transmitters switch off a moment after the last symbol
                if s > b.symbols.len() as f64 + 0.5 {
                    break;
                }
                let v = b.symbols[(s as usize).min(b.symbols.len() - 1)];
                f += k * (v as f64 * b.deviation - f);
                phase += std::f64::consts::TAU * (f + b.freq - FREQ as f64) / rate;
                *x += C32::new((b.amp * phase.cos()) as f32, (b.amp * phase.sin()) as f32);
            }
        }
        out
    }

    pub fn receive(iq: &[C32], rate: u32) -> HomeStatus {
        let mut r = Receiver::new(rate);
        // blocks of an odd size, so that frames fall across their borders
        for b in iq.chunks(rate as usize / 21) {
            r.process(b, FREQ as f64);
        }
        r.status
    }

    /// A made-up Tado device.
    fn eui(n: u8) -> [u8; 8] {
        [n, 0xB0 + n, 0x5E, 0x34, 7, 0, 0, 2]
    }

    /// Row of wake-up calls (`calls`), the message and the confirmation, with the real pauses.
    pub fn tado_talk(mut t: f64, seq: u8, from: u8, to: u8, calls: u16) -> Vec<Burst> {
        let (a, b) = (eui(from), eui(to));
        let mut out = Vec::new();
        for k in (0..calls).rev() {
            let n = (k as f64 * 12.4) as u16;
            let f = [0x25, seq, 0xCD, 0xAB, b[1], b[0], 0x82, 0x0E, n as u8, 0, 0x80, 0x3F];
            out.push(Burst::tado(t, &f));
            t += 0.003967;
        }
        let mut m = vec![0x69, 0xEC, seq];
        m.extend(b);
        m.extend(&a[..5]);
        m.extend((0..42).map(|k| (k * 91 + seq as usize * 57) as u8)); // scrambled
        out.push(Burst::tado(t, &m));
        t += out.last().unwrap().seconds() + 0.0011;
        let mut ack = vec![0x42, 0xEE, seq];
        ack.extend(a);
        ack.extend(b);
        ack.extend([0x04, 0x0D, 0xED, 0xC6, 0x35, 0x0C, 0x80, 0x3F, 0xFF, 0xFF]);
        out.push(Burst::tado(t, &ack));
        out
    }

    /// A message and its confirmation in each format, with a little of everything.
    fn conversation(gap: f64) -> Vec<Burst> {
        let mut list = Vec::new();
        let mut t = 0.1;
        for k in 0..5u8 {
            for speed in 0..3 {
                let fast = speed == 2;
                let seq = 3 * k + speed as u8; // the same number would be a repeat, also at another speed
                let ask = zwave::tests::frame(0xC0DE_0001, 1, [0x41, seq], 7, &[0x25, 1, 0xFF], fast);
                let ack = zwave::tests::frame(0xC0DE_0001, 7, [0x03, seq], 1, &[], fast);
                for f in [ask, ack] {
                    list.push(Burst::zwave(t, &f, speed));
                    t += list.last().unwrap().seconds() + gap;
                }
            }
            list.extend(tado_talk(t, k, 1, 2, 0));
            t = list.last().map(|b| b.at + b.seconds()).unwrap() + gap;
        }
        list
    }

    #[test]
    fn conversations_at_every_rate() {
        for rate in [2_000_000, 2_400_000, 4_000_000] {
            let list = conversation(0.004);
            let s = receive(&transmit(&list, rate as f64, 1.3, 20.0, 5), rate);
            let frames: Vec<u64> = s.channels.iter().map(|c| c.frames).collect();
            assert_eq!(frames, [10, 20, 10], "{rate}");
            assert_eq!(s.packets.len(), 40);
            for p in &s.packets {
                assert!(p.class == Class::Confirmation || p.confirmed, "{p:?}");
                assert!((p.snr_db - 20.0).abs() < 4.0, "{p:?}");
            }
            // two Tado devices; two Z-Wave nodes in one network
            assert_eq!(s.devices.len(), 4);
            let one = s.devices.iter().find(|d| d.device.system == System::ZWave).unwrap();
            assert_eq!((one.device.address, one.messages, one.asked, one.confirmed), (Address::Short(1), 15, 15, 15));
            assert!(s.packets.iter().any(|p| p.kind == "Switch"));
        }
    }

    #[test]
    fn tado_wakes_a_valve() {
        let mut list = tado_talk(0.1, 7, 1, 2, 21);
        list.extend(tado_talk(0.4, 8, 2, 1, 0));
        list.extend(tado_talk(0.7, 9, 1, 2, 21));
        let s = receive(&transmit(&list, 2.4e6, 1.0, 20.0, 8), 2_400_000);
        assert_eq!((s.received, s.packets.len(), s.devices.len()), (48, 8, 2), "{:#?}", s.packets);
        let (hub, valve) = (u64::from_le_bytes(eui(1)), u64::from_le_bytes(eui(2)));
        for call in [&s.packets[2], &s.packets[7]] {
            assert_eq!((call.class, call.count, call.from), (Class::WakeUp, 21, Some(Address::Long(hub))));
            assert_eq!(call.to, To::One(Address::Long(valve)));
        }
        let v = s.devices.iter().find(|d| d.device.address == Address::Long(valve)).unwrap();
        assert_eq!((v.listens, v.messages, v.confirmed), (Some(1.0), 1, 1));
    }

    /// A row of a whole second, which must not count as noise, and a message to all.
    #[test]
    fn long_call_to_all() {
        let mut list = tado_talk(0.1, 7, 1, 2, 0);
        for k in 0..254 {
            let f = [0x25, 9, 0xCD, 0xAB, 0xFF, 0xFF, 0x82, 0x0E, 0, 0, 0x80, 0x3F];
            list.push(Burst::tado(0.2 + k as f64 * 0.003967, &f));
        }
        let mut m = vec![0x49, 0xE8, 9, 0xFF, 0xFF];
        m.extend(&eui(1)[..5]);
        m.extend((0..30).map(|k| (k * 91 + 17) as u8));
        list.push(Burst::tado(0.2 + 254.0 * 0.003967, &m));
        let s = receive(&transmit(&list, 2.4e6, 1.4, 20.0, 8), 2_400_000);
        assert_eq!((s.received, s.packets.len(), s.devices.len()), (257, 4, 2));
        let hub = Some(Address::Long(u64::from_le_bytes(eui(1))));
        assert_eq!((s.packets[0].from, s.packets[0].to), (hub, To::All));
        assert_eq!((s.packets[1].from, s.packets[1].count), (hub, 254));
        assert!((s.packets[0].snr_db - 20.0).abs() < 2.5, "{}", s.packets[0].snr_db);
    }

    /// A transmitter with its frequencies swapped, and a receiver 9 kHz off.
    #[test]
    fn upside_down_and_off_frequency() {
        let mut list = conversation(0.004);
        for b in &mut list {
            b.freq += 9_000.0;
            b.symbols.iter_mut().for_each(|s| *s = -*s);
        }
        let s = receive(&transmit(&list, 2.4e6, 1.3, 20.0, 6), 2_400_000);
        assert_eq!(s.received, 40);
    }

    #[test]
    fn repeats_and_wrong_checksums() {
        let good = zwave::tests::frame(5, 3, [0x41, 9], 4, &[0x80, 2], true);
        let mut bad = good.clone();
        bad[9] ^= 1;
        let list = [Burst::zwave(0.1, &good, 2), Burst::zwave(0.2, &good, 2), Burst::zwave(0.3, &bad, 2)];
        let s = receive(&transmit(&list, 2.4e6, 0.5, 20.0, 7), 2_400_000);
        assert_eq!((s.received, s.channels[2].broken), (2, 1));
        assert!(s.packets[0].repeat && !s.packets[1].repeat && !s.packets[1].confirmed);
    }

    /// The confirmation got lost, so the message is sent again.
    #[test]
    fn repeated_message_counts_once() {
        let ask = zwave::tests::frame(5, 3, [0x41, 9], 4, &[0x80, 2], true);
        let ack = zwave::tests::frame(5, 4, [0x03, 9], 3, &[], true);
        for confirmed_twice in [false, true] {
            let mut list = vec![Burst::zwave(0.1, &ask, 2), Burst::zwave(0.2, &ask, 2), Burst::zwave(0.21, &ack, 2)];
            if confirmed_twice {
                list.push(Burst::zwave(0.11, &ack, 2));
            }
            let s = receive(&transmit(&list, 2.4e6, 0.4, 20.0, 7), 2_400_000);
            let d = &s.devices[0];
            assert_eq!((d.messages, d.repeats, d.asked, d.confirmed), (2, 1, 1, 1));
        }
    }

    /// Ten seconds of noise: nothing may appear.
    #[test]
    fn noise_gives_nothing() {
        let mut r = Receiver::new(2_400_000);
        for k in 0..20 {
            r.process(&transmit(&[], 2.4e6, 0.5, 0.0, 100 + k), FREQ as f64);
        }
        assert_eq!((r.status.received, r.status.packets.len()), (0, 0));
    }

    /// Writes 32 s with made-up devices, for screenshots and demonstrations:
    /// `HOME_DEMO=dir cargo test home_demo -- --ignored`
    #[test]
    #[ignore]
    fn home_demo() {
        let dir = std::env::var("HOME_DEMO").unwrap();
        let mut rng = Rng(3);
        let mut list = Vec::new();
        for k in 0..24u8 {
            let mut t = 1.0 + k as f64 * 1.25 + rng.uniform() * 0.3;
            let amp = 0.35 + rng.uniform() * 0.65;
            if k % 3 == 0 {
                // the bridge calls a valve, or a valve reports
                let valve = 2 + k / 3 % 4;
                let (a, b, calls) = if k % 2 == 0 { (1, valve, 21) } else { (valve, 1, 0) };
                for mut x in tado_talk(t, k, a, b, calls) {
                    x.amp = amp;
                    list.push(x);
                }
                continue;
            }
            let mut say = |mut b: Burst, amp: f64| {
                b.at = t;
                b.amp = amp;
                t += b.seconds() + 0.003;
                list.push(b);
            };
            let speed = [2, 1, 0][k as usize % 8 / 3];
            let nodes: [(u8, &[u8]); 4] = [(3, &[0x25, 3, 0xFF]), (5, &[0x31, 5, 1, 0x22, 0, 215]), (8, &[0x9F, 3, 1, 0, 5, 6, 7, 8, 9]), (12, &[0x80, 3, 90])];
            let (node, what) = nodes[k as usize % 4];
            let ask = zwave::tests::frame(0xC0DE_0001, node, [0x41, k & 15], 1, what, speed == 2);
            say(Burst::zwave(0.0, &ask, speed), amp);
            if k % 7 == 2 {
                say(Burst::zwave(0.0, &ask, speed), amp);
            }
            say(Burst::zwave(0.0, &zwave::tests::frame(0xC0DE_0001, 1, [0x03, k & 15], node, &[], speed == 2), speed), 0.8);
        }
        let iq = transmit(&list, 2.4e6, 32.0, 26.0, 4);
        let raw: Vec<u8> = iq.iter().flat_map(|x| [x.re, x.im]).map(|v| (v * 12.0 + 127.5).round().clamp(0.0, 255.0) as u8).collect();
        std::fs::write(format!("{dir}/demo_{FREQ}Hz_2400000sps.cu8"), raw).unwrap();
    }

    /// How many frames of 40 come through, for the documentation:
    /// `cargo test home_sensitivity -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn home_sensitivity() {
        for snr in [6, 8, 9, 10, 11, 12, 14] {
            let s = receive(&transmit(&conversation(0.004), 2.4e6, 1.3, snr as f64, 9), 2_400_000);
            let n: Vec<u64> = s.channels.iter().map(|c| c.frames).collect();
            println!("{snr} dB: Tado {} of 10, Z-Wave slow {} of 20, fast {} of 10", n[0], n[1], n[2]);
        }
    }
}
