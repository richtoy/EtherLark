//! Tado (the classic range, not Tado X): IEEE 802.15.4 frames in a radio layer of its own.
//!
//! Measured from the author's own devices, as no description was found:
//!
//! | | |
//! |---|---|
//! | Frequency | 868.33 MHz |
//! | Modulation | 2-FSK ±25 kHz, 50 kbit/s |
//! | Checksum | CRC-16, polynomial 0x8005, begins at 0xFFFF |
//!
//! ```text
//! AA AA AA AA │ D3 91 D3 91 │ length │ 802.15.4 header │ contents, encrypted … │ CRC (2)
//! ```
//!
//! The radiator valves sleep and listen once a second. To reach one, the bridge sends a row of 21
//! short wake-up frames, 4 ms apart, that count down to the real message.
//!
//! Two things are out of the ordinary. The wake-up frames name the valve by the last two bytes of
//! its address, the wrong way round. And in a message the first three bytes of the sender's address
//! are already scrambled; they are the maker's prefix, so those of the receiver do as well. All
//! Tado homes seem to use the same network number (ABCD), so it doesn't tell neighbours apart. Temperatures and heat demand are
//! encrypted, so all there is to see is who talks to whom, and when.

use super::ieee802154::{Address, Header, Kind};
use super::link::{Format, crc16, symbols};

pub const FREQ: f64 = 868_330_000.0;
const CRC: usize = 2;

pub fn format() -> Vec<Format> {
    vec![Format {
        baud: 50_000.0,
        manchester: false,
        start: symbols(&[0xAA, 0xD3, 0x91, 0xD3, 0x91], false),
        head: 1,
        // the length byte counts neither itself nor the CRC
        length: |h| (3..=125).contains(&h[0]).then_some(1 + h[0] as usize + CRC),
        check: |b| {
            let (data, sum) = b.split_at(b.len() - CRC);
            crc16(data, 0x8005, 0xFFFF) == u16::from_be_bytes([sum[0], sum[1]])
        },
        deviation: 14e3..40e3,
        preamble: 24.0,
    }]
}

/// Reads the 802.15.4 header inside a frame.
pub fn parse(b: &[u8]) -> Option<Header> {
    let mut h = super::ieee802154::parse(&b[1..b.len() - CRC])?;
    const LOW: u64 = 0xFF_FFFF_FFFF;
    // To all: the short address FFFF without a network number, against the standard, so it was read as
    // the network and the sender's address began too early.
    if let (Kind::Data, Some(0xFFFF), Some(Address::Short(_)), Some(Address::Long(_))) = (h.kind, h.network, h.to, h.from) {
        let from = b.get(6..14)?.iter().rev().fold(0, |v, &x| v << 8 | x as u64);
        h = Header { network: None, to: Some(Address::Short(0xFFFF)), from: Some(Address::Long(from)), ..h };
    }
    if let (Kind::Data, true, Some(Address::Long(from)), Some(Address::Long(to))) = (h.kind, h.secure, h.from, h.to) {
        h.from = Some(Address::Long(to & !LOW | from & LOW));
    }
    Some(h)
}

/// The part of an address that is never scrambled.
pub fn low_part(long: u64) -> u64 {
    long & 0xFF_FFFF_FFFF
}

/// Is `short`, from a wake-up frame, the device with this long address?
pub fn is_short_for(short: u16, long: u64) -> bool {
    short.swap_bytes() == long as u16
}
