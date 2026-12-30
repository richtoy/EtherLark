//! The header of an IEEE 802.15.4 frame, the standard below Zigbee, Thread and 6LoWPAN. Only the
//! header: the contents are left alone.
//!
//! ```text
//! control (2) │ sequence │ network, to │ network, from │ security │ contents
//! ```
//! Numbers are sent lowest byte first.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Address {
    Short(u16),
    Long(u64),
}

impl Address {
    pub fn is_broadcast(self) -> bool {
        self == Address::Short(0xFFFF)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Beacon,
    Data,
    Ack,
    Command,
    /// short frame of a row that wakes a sleeping receiver
    WakeUp,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub kind: Kind,
    pub secure: bool,
    pub ack_wanted: bool,
    pub sequence: Option<u8>,
    pub network: Option<u16>,
    pub to: Option<Address>,
    pub from: Option<Address>,
    /// how often the sender listens for wake-up calls, seconds
    pub listens: Option<f64>,
    /// bytes of the header up to here; what follows is security, information elements, contents
    pub len: usize,
}

struct Reader<'a>(&'a [u8], usize);

impl Reader<'_> {
    fn number(&mut self, n: usize) -> Option<u64> {
        let b = self.0.get(self.1..self.1 + n)?;
        self.1 += n;
        Some(b.iter().rev().fold(0, |v, &x| v << 8 | x as u64))
    }
    fn address(&mut self, mode: u16) -> Option<Option<Address>> {
        Some(match mode {
            2 => Some(Address::Short(self.number(2)? as u16)),
            3 => Some(Address::Long(self.number(8)?)),
            _ => None,
        })
    }
}

/// Reads the header of a frame without its checksum. None: not a frame of this standard.
pub fn parse(b: &[u8]) -> Option<Header> {
    if b.first()? & 0x0F == 5 {
        return wake_up(b);
    }
    let mut r = Reader(b, 0);
    let c = r.number(2)? as u16;
    let (to_mode, version, from_mode) = (c >> 10 & 3, c >> 12 & 3, c >> 14 & 3);
    if version == 3 || to_mode == 1 || from_mode == 1 {
        return None;
    }
    let kind = match c & 7 {
        0 => Kind::Beacon,
        1 => Kind::Data,
        2 => Kind::Ack,
        3 => Kind::Command,
        _ => return None,
    };
    let sequence = if version == 2 && c & 0x100 != 0 { None } else { Some(r.number(1)? as u8) };
    let same = c & 0x40 != 0;
    // which of the two network numbers are there
    let (to_net, from_net) = if version < 2 {
        (to_mode > 0, from_mode > 0 && !(same && to_mode > 0))
    } else {
        // the table of the 2015 edition
        match (to_mode, from_mode, same) {
            (0, 0, x) => (x, false),
            (0, _, x) => (false, !x),
            (_, 0, x) => (!x, false),
            (3, 3, x) => (!x, false),
            (_, _, x) => (true, !x),
        }
    };
    let net = if to_net { Some(r.number(2)? as u16) } else { None };
    let to = r.address(to_mode)?;
    let net2 = if from_net { Some(r.number(2)? as u16) } else { None };
    let from = r.address(from_mode)?;
    // the information elements come after the security header, which only some frames have
    let listens = if version == 2 && c & 0x208 == 0x200 { listens(&b[r.1..]) } else { None };
    Some(Header {
        kind,
        secure: c & 8 != 0,
        ack_wanted: c & 0x20 != 0,
        sequence,
        network: net2.or(net),
        to,
        from,
        listens,
        len: r.1,
    })
}

/// The "multipurpose" frame with its short control field of one byte, as Tado uses it for waking
/// up: control, sequence, network, to.
fn wake_up(b: &[u8]) -> Option<Header> {
    let mut r = Reader(b, 1);
    if b[0] >> 4 != 2 {
        return None; // other addresses than a short one of the receiver
    }
    Some(Header {
        kind: Kind::WakeUp,
        secure: false,
        ack_wanted: false,
        sequence: Some(r.number(1)? as u8),
        network: Some(r.number(2)? as u16),
        to: r.address(2)?,
        from: None,
        listens: None,
        len: r.1,
    })
}

/// Looks through the information elements for "coordinated sampled listening": the period, in
/// units of 320 µs. An element is a number (length in bits 0-6, kind in bits 7-14) and its data.
fn listens(b: &[u8]) -> Option<f64> {
    let mut r = Reader(b, 0);
    loop {
        let x = r.number(2)? as usize;
        match (x >> 7 & 0xFF, x & 0x7F, x >> 15) {
            (0x1A, 4.., 0) => return Some((r.number(4)? >> 16) as f64 * 320e-6).filter(|&s| s > 0.0),
            (0x7E | 0x7F, ..) | (_, _, 1) => return None,
            (_, len, _) => r.number(0).map(|_| r.1 += len)?,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headers() {
        // data, encrypted, wants an ack, one network number, short addresses
        let h = parse(&[0x69, 0x98, 7, 0xCD, 0xAB, 0x01, 0x00, 0x34, 0x12, 0xEE]).unwrap();
        assert_eq!((h.kind, h.secure, h.ack_wanted, h.sequence), (Kind::Data, true, true, Some(7)));
        assert_eq!((h.network, h.to, h.from), (Some(0xABCD), Some(Address::Short(1)), Some(Address::Short(0x1234))));
        assert_eq!(h.len, 9);
        // the shortest one: an ack of the first edition has only a sequence number
        let h = parse(&[0x02, 0x00, 9]).unwrap();
        assert_eq!((h.kind, h.sequence, h.from, h.len), (Kind::Ack, Some(9), None, 3));
        // long addresses, 2015 edition: one network number
        let mut b = vec![0x21, 0xEC, 1, 0xCD, 0xAB];
        b.extend([8, 7, 6, 5, 4, 3, 2, 1]);
        b.extend([1; 8]);
        let h = parse(&b).unwrap();
        assert_eq!((h.to, h.len), (Some(Address::Long(0x0102030405060708)), 21));
        // an ack that tells how often its sender listens: 3125 * 320 µs
        let mut a = vec![0x42, 0xEE, 1];
        a.extend([9; 16]);
        a.extend([0x04, 0x0D, 0xED, 0xC6, 0x35, 0x0C, 0x80, 0x3F]);
        let h = parse(&a).unwrap();
        assert_eq!((h.kind, h.listens, h.network), (Kind::Ack, Some(1.0), None));
        // wake-up call to 0x04B3, with a countdown
        let h = parse(&[0x25, 7, 0xCD, 0xAB, 0xB3, 0x04, 0x82, 0x0E, 0xF8, 0, 0x80, 0x3F]).unwrap();
        assert_eq!((h.kind, h.to, h.sequence), (Kind::WakeUp, Some(Address::Short(0x04B3)), Some(7)));
        for n in 0..b.len() {
            assert_eq!(parse(&b[..n]), None);
        }
    }
}
