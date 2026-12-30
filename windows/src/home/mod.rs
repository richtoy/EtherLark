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
/// From the middle to the outer edges of the channels, Hz.
pub const HALF_SPAN: f64 = 830_000.0;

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
            _ => format!("network {:04X}", self.network),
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
    /// frames in a row
    pub count: u32,
    /// begin of the first and end of the last, seconds of signal
    pub start: f64,
    pub end: f64,
    pub snr_db: f32,
    pub freq: f64,
    pub deviation: f32,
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
    /// messages that wanted a confirmation, and those that got one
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
        let links = vec![
            Link::new(r, tado::FREQ, 45e3, tado::format()),
            Link::new(r, zwave::FREQ_SLOW, 45e3, zwave::slow()),
            Link::new(r, zwave::FREQ_FAST, 80e3, zwave::fast()),
        ];
        let names = ["Tado", "Z-Wave", "Z-Wave fast"];
        let channels = links.iter().zip(names).map(|(l, name)| Channel { name, freq: l.freq, ..Default::default() }).collect();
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
        let airtime = p.end - p.start;
        st.received += 1;
        st.channels[link].frames += 1;
        st.channels[link].airtime += airtime;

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
            if let Some(o) = i.map(|i| &mut st.packets[i]) {
                if !o.confirmed {
                    o.confirmed = true;
                    confirms = o.from;
                }
                if let (None, To::One(a)) = (p.from, o.to) {
                    p.network = o.network;
                    p.from = Some(a);
                    p.to = o.from.map_or(To::Unknown, To::One);
                }
            }
        } else if p.class == Class::Message && p.sequence.is_some() {
            p.repeat = st.packets.iter().take(40).any(|o| {
                recent(o, REPEAT_S)
                    && o.network == p.network
                    && o.class == Class::Message
                    && (o.from, o.to, o.sequence, o.bytes, o.kind) == (p.from, p.to, p.sequence, p.bytes, p.kind)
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
            if p.class == Class::Message {
                d.messages += 1;
                d.repeats += p.repeat as u64;
                d.asked += p.ack_wanted as u64;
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
                o.snr_db = p.snr_db;
                return;
            }
        }
        p.clock = chrono::Local::now().format("%H:%M:%S").to_string();
        st.packets.push_front(p);
        st.packets.truncate(KEEP);
    }
}

fn recent_same(o: &Packet, p: &Packet) -> bool {
    p.start - o.end < TOGETHER_S && (o.system, o.network, o.from, o.to) == (p.system, p.network, p.from, p.to)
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
        count: 1,
        start: f.start,
        end: f.end,
        snr_db: f.snr_db,
        freq: f.freq,
        deviation: f.deviation,
    }
}

fn tado_packet(f: &Frame) -> Option<Packet> {
    use ieee802154::Kind;
    let h = ieee802154::parse(tado::payload(&f.bytes))?;
    let (class, kind) = match h.kind {
        Kind::Beacon => (Class::Message, "Beacon"),
        Kind::Data => (Class::Message, "Message"),
        Kind::Ack => (Class::Confirmation, "Confirmation"),
        Kind::Command => (Class::Message, "Network management"),
        Kind::WakeUp => (Class::WakeUp, "Wake-up call"),
        Kind::Other => (Class::Message, "Other"),
    };
    Some(Packet {
        network: h.network.unwrap_or(0) as u32,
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

    fn data(seq: u8, from: u16, to: u16) -> Vec<u8> {
        let mut b = vec![0x69, 0x98, seq, 0xCD, 0xAB];
        b.extend(to.to_le_bytes());
        b.extend(from.to_le_bytes());
        b.extend((0..40).map(|k| (k * 91 + seq as usize) as u8));
        b
    }

    /// A message and its confirmation in each format, with a little of everything.
    fn conversation(gap: f64) -> Vec<Burst> {
        let mut list = Vec::new();
        let mut t = 0.1;
        for k in 0..5u8 {
            for speed in 0..3 {
                let fast = speed == 2;
                let ask = zwave::tests::frame(0xC0DE_0001, 1, [0x41, k], 7, &[0x25, 1, 0xFF], fast);
                let ack = zwave::tests::frame(0xC0DE_0001, 7, [0x03, k], 1, &[], fast);
                for f in [ask, ack] {
                    list.push(Burst::zwave(t, &f, speed));
                    t += list.last().unwrap().seconds() + gap;
                }
            }
            list.push(Burst::tado(t, &data(k, 0x1111, 0x2222)));
            t += list.last().unwrap().seconds() + gap;
            list.push(Burst::tado(t, &[0x02, 0x00, k]));
            t += list.last().unwrap().seconds() + gap;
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

    /// A strong and a weak one at the same time on neighbouring channels, and a mistuned receiver.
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
            let mut say = |mut b: Burst, amp: f64| {
                b.amp = amp;
                t += b.seconds() + 0.003;
                list.push(b);
            };
            if k % 3 == 0 {
                let valve = 0x1A01 + (k as u16 % 4) * 0x11;
                say(Burst::tado(t, &data(k, valve, 0x0001)), amp);
                say(Burst::tado(t, &[0x02, 0x00, k]), 0.6);
            } else {
                let speed = [2, 1, 0][k as usize % 8 / 3];
                let (node, what): (u8, &[u8]) = [(3, &[0x25, 3, 0xFF][..]), (5, &[0x31, 5, 1, 0x22, 0, 215]), (8, &[0x9F, 3, 1, 0, 5, 6, 7, 8, 9]), (12, &[0x80, 3, 90])][k as usize % 4];
                let ask = zwave::tests::frame(0xC0DE_0001, node, [0x41, k & 15], 1, what, speed == 2);
                say(Burst::zwave(t, &ask, speed), amp);
                if k % 7 == 2 {
                    say(Burst::zwave(t + 0.03, &ask, speed), amp);
                }
                say(Burst::zwave(t, &zwave::tests::frame(0xC0DE_0001, 1, [0x03, k & 15], node, &[], speed == 2), speed), 0.8);
            }
        }
        let iq = transmit(&list, 2.4e6, 32.0, 26.0, 4);
        let raw: Vec<u8> = iq.iter().flat_map(|x| [x.re, x.im]).map(|v| (v * 40.0 + 127.5).round().clamp(0.0, 255.0) as u8).collect();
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
