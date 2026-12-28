//! Wi-Fi, Bluetooth and Logitech reception for both RF Analyzer apps (receive only, HackRF, 20 MS/s).
//!
//! ```text
//!  Windows app (windows/)  ── Rust calls ──┐
//!                                          ├─▶ worker::Worker ─▶ wifi / ofdm / ble / btclassic / logitech
//!  Android app (app/)      ── android.rs ──┘        │
//!          ▲ JNI: raw bytes in, JSON tables out     └─▶ Snapshot (tables) 4 times a second
//! ```
//!
//! The decoders know nothing about the radio or the screen: the app feeds blocks of samples with
//! their centre frequency, does the retuning ([`worker::WirelessParams::channel_at`] says to
//! where) and draws the tables it gets back.
pub mod ble;
pub mod bleconn;
pub mod btclassic;
pub mod example;
mod lanes;
pub mod logitech;
pub mod ofdm;
pub mod wifi;
pub mod worker;

#[cfg(target_os = "android")]
mod android;
pub mod session;

/// One complex IQ sample (re = I, im = Q), 32-bit floats, full scale ±1.
pub type C32 = rustfft::num_complex::Complex32;

/// a · b + c. ARM has it as one instruction; elsewhere it could be a slow function.
#[inline(always)]
pub(crate) fn mul_add(a: f32, b: f32, c: f32) -> f32 {
    if cfg!(target_arch = "aarch64") {
        a.mul_add(b, c)
    } else {
        a * b + c
    }
}
