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
//! The radiator valves sleep and listen once a second. To reach one, the bridge sends a row of
//! short wake-up frames that count down to the real message. Temperatures and heat demand are
//! encrypted, so all there is to see is who talks to whom, and when.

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

/// The 802.15.4 frame inside.
pub fn payload(b: &[u8]) -> &[u8] {
    &b[1..b.len() - CRC]
}
