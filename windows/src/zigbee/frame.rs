//! What a frame says on its outside: the header of IEEE 802.15.4 ([`crate::home::ieee802154`]) and
//! behind it that of the Zigbee network layer.
//!
//! ```text
//! 802.15.4 header   │ Zigbee header                                  │ security       │ encrypted │ sums
//! from hop to hop   │ from the first sender to the last receiver     │ counter, maker │           │
//! ```
//! A lamp passes messages on, so the two pairs of addresses can differ. The contents are left alone, and so are
//! the parts that say what a message is for, where a network sends them in the open.

use crate::home::ieee802154::{self, Address, Header, Kind};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Family {
    Zigbee,
    /// switches without a battery, which live on the press of the button
    GreenPower,
    /// Thread, below Matter
    Thread,
    /// IEEE 802.15.4 of some kind: a confirmation, or a network that doesn't tell
    Other,
}

impl Family {
    pub fn name(self) -> &'static str {
        match self {
            Family::Zigbee => "Zigbee",
            Family::GreenPower => "Green Power",
            Family::Thread => "Thread",
            Family::Other => "802.15.4",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Class {
    Message,
    Confirmation,
    /// keeps the network going: questions of sleeping devices, route finding, ...
    Upkeep,
}

/// What a beacon tells about its network.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Beacon {
    /// takes new devices now
    pub open: bool,
    /// steps from the centre of the network
    pub depth: Option<u8>,
}

/// The Zigbee network layer's header.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Network {
    pub from: u16,
    pub to: u16,
    pub radius: u8,
    pub sequence: u8,
    /// long addresses, if given
    pub from_long: Option<u64>,
    pub to_long: Option<u64>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Parsed {
    pub mac: Header,
    pub family: Family,
    pub class: Class,
    /// in words
    pub what: &'static str,
    pub network: Option<Network>,
    /// long address of the one who sent this frame (not of the first sender)
    pub hop_long: Option<u64>,
    pub secure: bool,
    pub beacon: Option<Beacon>,
    /// where the contents start, which nobody looks at
    pub contents: usize,
}

struct Reader<'a>(&'a [u8], usize);

impl Reader<'_> {
    fn number(&mut self, n: usize) -> Option<u64> {
        let b = self.0.get(self.1..self.1 + n)?;
        self.1 += n;
        Some(b.iter().rev().fold(0, |v, &x| v << 8 | x as u64))
    }
}

/// `b`: a frame without its checksum. None: not one of these.
pub fn parse(b: &[u8]) -> Option<Parsed> {
    let mac = ieee802154::parse(b)?;
    let rest = b.get(mac.len..)?;
    let mut p = Parsed {
        family: Family::Other,
        class: Class::Message,
        what: "Message",
        network: None,
        hop_long: match mac.from {
            Some(Address::Long(n)) => Some(n),
            _ => None,
        },
        secure: mac.secure,
        beacon: None,
        contents: mac.len,
        mac,
    };
    match p.mac.kind {
        Kind::Ack => {
            (p.class, p.what) = (Class::Confirmation, "Confirmation");
        }
        Kind::WakeUp => p.what = "Wake-up call",
        Kind::Beacon => beacon(&mut p, rest),
        Kind::Command => command(&mut p, rest),
        Kind::Data if p.mac.secure => {
            // Zigbee never encrypts at this level. Thread does, with a numbered key
            let key = rest.first().map_or(0, |c| c >> 3 & 3);
            if key == 1 || key == 2 {
                p.family = Family::Thread;
            }
        }
        Kind::Data => data(&mut p, rest),
    }
    Some(p)
}

fn beacon(p: &mut Parsed, b: &[u8]) {
    (p.class, p.what) = (Class::Upkeep, "Here is a network");
    // superframe (2), reserved slots (1 + 3 each), waiting messages (1 + 2 or 8 each)
    let open = b.get(1).is_some_and(|s| s & 0x80 != 0);
    let slots = b.get(2).map_or(0, |g| g & 7) as usize;
    let at = 3 + if slots > 0 { 1 + 3 * slots } else { 0 };
    let Some(&waiting) = b.get(at) else { return };
    let at = at + 1 + (waiting & 7) as usize * 2 + (waiting >> 4 & 7) as usize * 8;
    p.contents += at.min(b.len());
    let mut depth = None;
    match b.get(at..) {
        // Zigbee: 0, then the version in the upper half of the next byte
        Some([0, v, d, ..]) if v >> 4 == 2 => {
            p.family = Family::Zigbee;
            depth = Some(d >> 3 & 15);
        }
        Some([3, ..]) => p.family = Family::Thread,
        _ => {}
    }
    p.beacon = Some(Beacon { open, depth });
}

fn command(p: &mut Parsed, b: &[u8]) {
    p.class = Class::Upkeep;
    if p.mac.secure {
        p.what = "Network upkeep";
        p.family = Family::Thread;
        return;
    }
    p.what = match b.first() {
        Some(1) => "Asks to join",
        Some(2) => "Answer to a newcomer",
        Some(3) => "Leaves the network",
        Some(4) => "Anything for me?",
        Some(5) => "Two networks with one number",
        Some(6) => "Lost its network",
        Some(7) => "Which networks are here?",
        Some(8) => "Network moves",
        _ => "Network upkeep",
    };
}

fn data(p: &mut Parsed, b: &[u8]) {
    let Some(&c) = b.first() else {
        // e.g. the answer that there is nothing
        (p.class, p.what) = (Class::Upkeep, "Empty");
        return;
    };
    // 6LoWPAN, compressed IPv6: Thread's first contact is without encryption at this level
    if c >> 5 == 3 || c == 0x41 {
        p.family = Family::Thread;
        (p.class, p.what) = (Class::Upkeep, "Network upkeep");
        return;
    }
    match c >> 2 & 15 {
        2 => zigbee(p, b),
        // (these switches call everybody and give no sender; in other networks the same bits mean something else)
        3 if p.mac.from.is_none() => {
            p.family = Family::GreenPower;
            p.what = if c & 3 == 0 { "Button pressed" } else { "Switch makes itself known" };
            // with a second byte, whose bits 3 and 4 tell about the security
            p.secure = c & 0x80 != 0 && b.get(1).is_some_and(|e| e >> 3 & 3 == 3);
        }
        _ => {}
    }
}

fn zigbee(p: &mut Parsed, b: &[u8]) {
    let mut r = Reader(b, 0);
    let Some(c) = r.number(2) else { return };
    if c & 3 == 3 {
        // directly to whoever is near, without a network: touchlink
        p.family = Family::Zigbee;
        p.what = "Holding a device close to pair it";
        p.contents += 2;
        return;
    }
    let mut header = || {
        let (to, from) = (r.number(2)? as u16, r.number(2)? as u16);
        let (radius, sequence) = (r.number(1)? as u8, r.number(1)? as u8);
        let to_long = if c & 0x0800 != 0 { Some(r.number(8)?) } else { None };
        let from_long = if c & 0x1000 != 0 { Some(r.number(8)?) } else { None };
        if c & 0x0100 != 0 {
            r.number(1)?;
        }
        if c & 0x0400 != 0 {
            // the way there: count, place, lamps on it
            let n = r.number(1)? as usize;
            r.number(1)?;
            for _ in 0..n {
                r.number(2)?;
            }
        }
        Some(Network { from, to, radius, sequence, from_long, to_long })
    };
    let Some(n) = header() else { return };
    p.family = Family::Zigbee;
    p.secure = c & 0x0200 != 0;
    if p.secure {
        // control, counter, long address of the one who encrypted it: that is each hop anew, number of the key
        let long = (|| {
            let c = r.number(1)?;
            r.number(4)?;
            let long = if c & 0x20 != 0 { Some(r.number(8)?) } else { None };
            if c >> 3 & 3 == 1 {
                r.number(1)?;
            }
            Some(long)
        })();
        p.hop_long = long.flatten().or(p.hop_long);
    }
    if n.from_long.is_some() && p.mac.from == Some(Address::Short(n.from)) {
        p.hop_long = p.hop_long.or(n.from_long);
    }
    p.contents += r.1;
    if c & 3 == 1 {
        // commands of the network are encrypted too, but how far they go tells them apart
        p.class = Class::Upkeep;
        p.what = match (n.to, n.radius) {
            (0xFFFC, 1) => "Hello, neighbours",
            (0xFFF8.., _) => "Which way to ...?",
            _ => "Network upkeep",
        };
    }
    p.network = Some(n);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lamp passes on what the bridge sent to everybody.
    #[test]
    fn zigbee_headers() {
        let mut b = vec![0x41, 0x88, 9, 0x34, 0x12, 0xFF, 0xFF, 0x0B, 0xA0]; // 802.15.4
        b.extend([0x08, 0x02, 0xFD, 0xFF, 1, 0, 29, 77]); // Zigbee, with security
        b.extend([0x28, 1, 2, 3, 4, 8, 7, 6, 5, 4, 3, 2, 1, 0]); // counter, long address, key
        b.extend([0xEE; 12]);
        let p = parse(&b).unwrap();
        assert_eq!((p.family, p.class, p.secure), (Family::Zigbee, Class::Message, true));
        assert_eq!(p.network, Some(Network { from: 1, to: 0xFFFD, radius: 29, sequence: 77, from_long: None, to_long: None }));
        assert_eq!((p.mac.from, p.hop_long), (Some(Address::Short(0xA00B)), Some(0x0102030405060708)));
        assert_eq!(p.contents, b.len() - 12);
        // cut off anywhere, it must not panic
        for n in 0..b.len() {
            parse(&b[..n]);
        }
    }

    #[test]
    fn kinds() {
        let what = |b: &[u8]| parse(b).map(|p| (p.family, p.what)).unwrap();
        // a battery device asks its lamp
        assert_eq!(what(&[0x63, 0x88, 1, 0x34, 0x12, 0x0B, 0xA0, 0x0C, 0xB0, 4]), (Family::Other, "Anything for me?"));
        assert_eq!(what(&[0x02, 0, 1]), (Family::Other, "Confirmation"));
        // Green Power: no sender, to all networks
        assert_eq!(what(&[0x01, 0x08, 5, 0xFF, 0xFF, 0xFF, 0xFF, 0x0C, 1, 2, 3, 4, 0x22]), (Family::GreenPower, "Button pressed"));
        // the same bits with a sender: another kind of network
        assert_eq!(what(&[0x41, 0x88, 5, 0x34, 0x12, 0xFF, 0xFF, 1, 0, 0x0C, 1, 2, 3, 4, 0x22]).0, Family::Other);
        // Thread: encrypted below, key number in use
        let thread = [0x69, 0x98, 1, 0x34, 0x12, 0, 4, 0, 8, 0x0D, 1, 0, 0, 0, 1, 0xEE, 0xEE];
        assert_eq!(what(&thread), (Family::Thread, "Message"));
        // beacons: closed Zigbee network, 2 steps from its centre
        let mut b = vec![0x00, 0x80, 7, 0x34, 0x12, 0x0B, 0xA0, 0xFF, 0x4F, 0, 0];
        b.extend([0, 0x22, 0x94, 8, 7, 6, 5, 4, 3, 2, 1, 0xFF, 0xFF, 0xFF, 0]);
        let p = parse(&b).unwrap();
        assert_eq!((p.family, p.beacon), (Family::Zigbee, Some(Beacon { open: false, depth: Some(2) })));
    }
}
