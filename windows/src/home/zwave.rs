//! Z-Wave: the radio layer of ITU-T G.9959, as used in Europe.
//!
//! | Speed | Frequency | Coding | Checksum |
//! |---|---|---|---|
//! | 9.6 kbit/s | 868.42 MHz | FSK ±20 kHz, Manchester | XOR of all bytes |
//! | 40 kbit/s | 868.40 MHz | FSK ±20 kHz | XOR of all bytes |
//! | 100 kbit/s | 869.85 MHz | GFSK ±29 kHz | CRC-16 (0x1021, begins at 0x1D0F) |
//!
//! ```text
//! 55 55 … F0 │ home ID (4) │ from │ control (2) │ length │ to │ contents … │ checksum
//! ```
//!
//! The home ID belongs to one network, and the node numbers count within it. The contents begin
//! with the "command class", the kind of function: switch, meter, battery… This decoder names the
//! class and goes no further: what a neighbour's sensor reports is nobody's business.
//!
//! Which of the two frequencies is a 1 doesn't matter here: the start pattern tells.

use super::link::{Format, crc16, symbols};

pub const FREQ_SLOW: f64 = 868_400_000.0;
pub const FREQ_FAST: f64 = 869_850_000.0;

/// Shortest frame: the header with a checksum and no contents.
const HEADER: usize = 9;

fn length(max: usize, checksum: usize, head: &[u8]) -> Option<usize> {
    let n = head[7] as usize;
    let kind = head[5] & 0x0F;
    ((HEADER + checksum..=max).contains(&n) && matches!(kind, 1 | 2 | 3 | 5 | 8) && (1..=232).contains(&head[4])).then_some(n)
}

/// The formats at 868.4 MHz: 9.6 and 40 kbit/s.
pub fn slow() -> Vec<Format> {
    let format = |baud, manchester, start: &[u8]| Format {
        baud,
        manchester,
        start: symbols(start, manchester),
        head: HEADER,
        length: |h| length(64, 1, h),
        check: |b| b.iter().fold(0xFF, |c, x| c ^ x) == 0,
        deviation: 10e3..32e3,
        preamble: 64.0,
    };
    vec![format(19_200.0, true, &[0x55, 0xF0]), format(40_000.0, false, &[0x55, 0x55, 0xF0])]
}

/// The format at 869.85 MHz: 100 kbit/s.
pub fn fast() -> Vec<Format> {
    vec![Format {
        baud: 100_000.0,
        manchester: false,
        start: symbols(&[0x55, 0x55, 0xF0], false),
        head: HEADER,
        length: |h| length(170, 2, h),
        check: |b| {
            let (data, sum) = b.split_at(b.len() - 2);
            crc16(data, 0x1021, 0x1D0F) == u16::from_be_bytes([sum[0], sum[1]])
        },
        deviation: 14e3..45e3,
        preamble: 304.0,
    }]
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Single,
    Multicast,
    Ack,
    Explore,
}

/// What the header says.
#[derive(Clone, Debug, PartialEq)]
pub struct Header {
    pub home: u32,
    pub from: u8,
    /// None: several nodes; 255 = all
    pub to: Option<u8>,
    pub kind: Kind,
    pub ack_wanted: bool,
    pub sequence: u8,
    /// nodes that pass the frame on
    pub via: Vec<u8>,
    pub class: Option<u8>,
}

/// Reads a frame with a correct checksum of `sum` bytes.
pub fn parse(b: &[u8], sum: usize) -> Option<Header> {
    let end = b.len().checked_sub(sum)?;
    if end < HEADER {
        return None;
    }
    let mut contents = &b[HEADER..end];
    let kind = match b[5] & 0x0F {
        2 => Kind::Multicast,
        3 => Kind::Ack,
        5 => Kind::Explore,
        _ => Kind::Single,
    };
    let mut via = Vec::new();
    let mut kind = kind;
    if b[5] & 0x80 != 0 || b[5] & 0x0F == 8 {
        // routed: status, number of repeaters and where the frame is, the repeaters
        let n = (*contents.get(1)? >> 4) as usize;
        via = contents.get(2..2 + n)?.to_vec();
        if contents[0] & 0x01 != 0 && contents.len() <= 2 + n + 1 {
            kind = Kind::Ack; // on its way back, with nothing in it
        }
        contents = &contents[2 + n..];
    }
    let class = match kind {
        Kind::Single => contents.first(),
        // which nodes: a byte in place of `to`, and up to 29 more
        Kind::Multicast => contents.get((b[8] & 0x1F) as usize),
        _ => None,
    };
    Some(Header {
        home: u32::from_be_bytes([b[0], b[1], b[2], b[3]]),
        from: b[4],
        to: (kind != Kind::Multicast).then_some(b[8]),
        kind,
        ack_wanted: b[5] & 0x40 != 0,
        sequence: b[6] & 0x0F,
        via,
        class: class.copied(),
    })
}

/// Encrypted contents?
pub fn is_secure(class: u8) -> bool {
    matches!(class, 0x98 | 0x9F)
}

/// Name of a command class.
pub fn class_name(c: u8) -> &'static str {
    match c {
        0x00 => "Are you there?",
        0x01 => "Network management",
        0x20 => "Basic on/off/level",
        0x22 => "Status",
        0x25 => "Switch",
        0x26 => "Dimmer or blind",
        0x2B | 0x2C | 0x2D => "Scene",
        0x30 => "Sensor (on/off)",
        0x31 => "Sensor (value)",
        0x32 => "Meter",
        0x33 => "Colour lamp",
        0x40 | 0x42 | 0x43 | 0x44 | 0x45 | 0x46 | 0x47 => "Thermostat",
        0x55 => "Part of a long message",
        0x56 => "Message with extra checksum",
        0x59 | 0x85 | 0x8E => "Association",
        0x5A => "Restarted",
        0x5B => "Button or scene",
        0x5E => "Device information",
        0x60 => "Multi-channel",
        0x62 | 0x63 | 0x4C | 0x76 => "Door lock",
        0x66 => "Garage door",
        0x6C => "Supervised message",
        0x70 => "Configuration",
        0x71 => "Alarm or notification",
        0x72 => "Manufacturer",
        0x73 => "Transmit power",
        0x75 => "Protection",
        0x77 => "Name and place",
        0x7A => "Firmware update",
        0x80 => "Battery",
        0x81 | 0x8A | 0x8B => "Clock",
        0x84 => "Wake-up",
        0x86 => "Version",
        0x87 => "Indicator",
        0x8F => "Several commands",
        0x98 => "Encrypted (S0)",
        0x9F => "Encrypted (S2)",
        _ => "Other command",
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// A frame as bytes, with its checksum.
    pub fn frame(home: u32, from: u8, control: [u8; 2], to: u8, contents: &[u8], fast: bool) -> Vec<u8> {
        let mut b = home.to_be_bytes().to_vec();
        let n = HEADER + contents.len() + if fast { 2 } else { 1 };
        b.extend([from, control[0], control[1], n as u8, to]);
        b.extend(contents);
        if fast {
            let c = crc16(&b, 0x1021, 0x1D0F);
            b.extend(c.to_be_bytes());
        } else {
            b.push(b.iter().fold(0xFF, |c, x| c ^ x));
        }
        b
    }

    /// The example in the documentation of waving-z, a decoder written by others: node 1 tells
    /// node 7 to switch on.
    #[test]
    fn known_frame() {
        let b = frame(0xD6B2_6208, 1, [0x41, 0x03], 7, &[0x25, 0x01, 0xFF], false);
        assert_eq!(b[..12], [0xD6, 0xB2, 0x62, 0x08, 0x01, 0x41, 0x03, 0x0D, 0x07, 0x25, 0x01, 0xFF]);
        assert!((slow()[1].check)(&b) && (slow()[1].length)(&b[..9]) == Some(13));
        let h = parse(&b, 1).unwrap();
        assert_eq!((h.from, h.to, h.kind, h.ack_wanted, h.sequence), (1, Some(7), Kind::Single, true, 3));
        assert_eq!(h.class.map(class_name), Some("Switch"));
    }

    #[test]
    fn routed_and_multicast() {
        let b = frame(1, 1, [0xC1, 0x05], 9, &[0x00, 0x20, 4, 6, 0x32, 0x01], true);
        assert!((fast()[0].check)(&b));
        let h = parse(&b, 2).unwrap();
        assert_eq!((h.via, h.class), (vec![4, 6], Some(0x32)));
        // number of repeaters larger than the frame
        assert_eq!(parse(&frame(1, 1, [0xC1, 5], 9, &[0, 0xF0, 4], true), 2), None);
        let h = parse(&frame(1, 1, [0x02, 5], 0x02, &[0xFF, 0x01, 0x25, 1, 0], true), 2).unwrap();
        assert_eq!((h.to, h.class), (None, Some(0x25)));
        for n in 0..20 {
            parse(&vec![0xFF; n], 1);
        }
    }
}
