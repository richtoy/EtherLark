//! IQ sources: RTL-SDR and HackRF (through their DLLs), rtl_tcp, web receivers and IQ files.
//!
//! Every source implements [`Source`]. `start` spawns the source's own thread (or registers a
//! driver callback), which converts the device's raw samples to `C32` and sends them as
//! [`IqBlock`]s over a bounded channel to the engine. When that thread ends it drops the
//! `Sender`, and the engine sees the channel disconnect ("the source stopped").
//! The RTL-SDR and HackRF libraries are linked statically (see build.rs).

pub mod file;
pub mod hackrf;
pub mod kiwi;
pub mod rtlsdr;
pub mod rtltcp;

use crate::dsp::C32;
use crate::settings::{FileFormat, SourceConfig, SourceKind};
use crossbeam_channel::{SendTimeoutError, Sender, TrySendError};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// A block of samples as delivered by a source.
pub struct IqBlock {
    pub samples: Vec<C32>,
    /// The same samples in the source's native format, for recording.
    pub raw: Vec<u8>,
    /// Hardware centre frequency the block was received at (Hz, without converter offset)
    pub frequency: u64,
    pub rate: u32,
    /// The samples don't follow on from the block before: somebody jumped in a recording.
    pub jumped: bool,
    /// Blocks before this one were thrown away, because the engine was too far behind.
    pub lost: bool,
}

/// Hands a block over from a USB driver's callback, which must never wait: the engine may be
/// waiting for that same driver thread, to stop the radio or to have a new frequency confirmed, and
/// then neither would ever go on. So without room in the channel the block is thrown away; `gap`
/// remembers it for the next one. False when the engine has gone.
fn offer(tx: &Sender<IqBlock>, mut blk: IqBlock, gap: &AtomicBool) -> bool {
    blk.lost = gap.swap(false, Ordering::Relaxed);
    match tx.try_send(blk) {
        Ok(()) => true,
        Err(TrySendError::Full(_)) => {
            gap.store(true, Ordering::Relaxed);
            true
        }
        Err(TrySendError::Disconnected(_)) => false,
    }
}

/// Hands a block over from a thread of our own (network, file), which waits for room: nothing is
/// lost there. It stops waiting when `running` is cleared, because whoever does that then waits for
/// this thread to end. False when the thread has to end.
fn deliver(tx: &Sender<IqBlock>, mut blk: IqBlock, running: &AtomicBool) -> bool {
    loop {
        match tx.send_timeout(blk, Duration::from_millis(50)) {
            Ok(()) => return true,
            Err(SendTimeoutError::Timeout(b)) if running.load(Ordering::Relaxed) => blk = b,
            Err(_) => return false,
        }
    }
}

/// The settings that a radio did not take, as an error for the user.
fn refused(radio: &str, what: &[String]) -> Result<(), String> {
    if what.is_empty() { Ok(()) } else { Err(format!("The {radio} did not accept: {}", what.join(", "))) }
}

/// Common interface of all IQ sources. `Send` because the engine thread owns the boxed source.
pub trait Source: Send {
    /// Starts streaming into `tx`.
    fn start(&mut self, tx: Sender<IqBlock>) -> Result<(), String>;
    fn stop(&mut self);
    /// Applies changed settings (frequency, sample rate, gains...). An error names those that the
    /// radio refused; the others do count. A refused frequency is tried again with the next change,
    /// whatever that is. The rest is not, or a sweep would hear about a gain with each retune.
    fn apply(&mut self, cfg: &SourceConfig) -> Result<(), String>;
    fn raw_format(&self) -> FileFormat;
    fn description(&self) -> String;
    /// Gain steps in tenths of dB (RTL-SDR).
    fn gains(&self) -> Vec<i32> {
        Vec::new()
    }
    /// For files: the frequency and rate are given by the file.
    fn fixed_tuning(&self) -> Option<(u64, u32)> {
        None
    }
    /// For web receivers: the rate that they chose.
    fn rate(&self) -> Option<u32> {
        None
    }
    /// For web receivers: why the other end didn't want to go on, if it said so.
    fn refused(&self) -> Option<String> {
        None
    }
    /// The first settings that the radio refused, if any. It runs all the same.
    fn warning(&mut self) -> Option<String> {
        None
    }
    /// For files: pause, jump and loop.
    fn playback(&self) -> Option<std::sync::Arc<file::Playback>> {
        None
    }
}

/// Creates (but doesn't start) the source chosen in the settings.
pub fn open(cfg: &SourceConfig) -> Result<Box<dyn Source>, String> {
    match cfg.kind {
        SourceKind::RtlSdr => Ok(Box::new(rtlsdr::RtlSdrSource::open(cfg)?)),
        SourceKind::HackRf => Ok(Box::new(hackrf::HackRfSource::open(cfg)?)),
        SourceKind::RtlTcp => Ok(Box::new(rtltcp::RtlTcpSource::open(cfg)?)),
        SourceKind::Kiwi => Ok(Box::new(kiwi::KiwiSource::open(cfg)?)),
        SourceKind::File => Ok(Box::new(file::FileSource::open(cfg)?)),
    }
}

/// Hardware frequency for a displayed frequency (subtracts the converter offset).
pub fn hw_freq(cfg: &SourceConfig) -> u64 {
    (cfg.frequency as i64 - cfg.freq_offset).max(0) as u64
}

// Raw → C32 converters. Raw IQ is interleaved I,Q,I,Q...; `chunks_exact(k)` walks it one
// complex sample (k bytes) at a time and ignores a trailing partial sample. All scale to ±1.

/// Unsigned 8-bit (RTL-SDR): 0..255 with the zero point at ~127.4.
pub fn convert_u8(raw: &[u8], out: &mut Vec<C32>) {
    out.reserve(raw.len() / 2);
    for p in raw.chunks_exact(2) {
        out.push(C32::new(
            (p[0] as f32 - 127.4) / 128.0,
            (p[1] as f32 - 127.4) / 128.0,
        ));
    }
}

/// Signed 8-bit (HackRF): reinterpret each byte as i8 (`as i8` keeps the bit pattern).
pub fn convert_i8(raw: &[u8], out: &mut Vec<C32>) {
    out.reserve(raw.len() / 2);
    for p in raw.chunks_exact(2) {
        out.push(C32::new(
            p[0] as i8 as f32 / 128.0,
            p[1] as i8 as f32 / 128.0,
        ));
    }
}

/// Signed 16-bit little-endian, 4 bytes per complex sample.
pub fn convert_i16(raw: &[u8], out: &mut Vec<C32>) {
    out.reserve(raw.len() / 4);
    for p in raw.chunks_exact(4) {
        let i = i16::from_le_bytes([p[0], p[1]]) as f32 / 32768.0;
        let q = i16::from_le_bytes([p[2], p[3]]) as f32 / 32768.0;
        out.push(C32::new(i, q));
    }
}

/// 32-bit float little-endian, 8 bytes per complex sample (already ±1).
pub fn convert_f32(raw: &[u8], out: &mut Vec<C32>) {
    out.reserve(raw.len() / 8);
    for p in raw.chunks_exact(8) {
        let i = f32::from_le_bytes([p[0], p[1], p[2], p[3]]);
        let q = f32::from_le_bytes([p[4], p[5], p[6], p[7]]);
        out.push(C32::new(i, q));
    }
}

pub fn convert(fmt: FileFormat, raw: &[u8], out: &mut Vec<C32>) {
    match fmt {
        FileFormat::Cu8 => convert_u8(raw, out),
        FileFormat::Cs8 => convert_i8(raw, out),
        FileFormat::Cs16 => convert_i16(raw, out),
        FileFormat::Cf32 => convert_f32(raw, out),
    }
}

/// Loads a DLL from the executable's folder first, then the normal search path.
#[allow(dead_code)]
pub fn load_library(names: &[&str]) -> Result<libloading::Library, String> {
    let mut errors = Vec::new();
    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.to_path_buf()));
    for name in names {
        if let Some(dir) = &exe_dir {
            let p = dir.join(name);
            if p.exists() {
                match unsafe { libloading::Library::new(&p) } {
                    Ok(l) => return Ok(l),
                    Err(e) => errors.push(format!("{}: {e}", p.display())),
                }
            }
        }
        match unsafe { libloading::Library::new(*name) } {
            Ok(l) => return Ok(l),
            Err(e) => errors.push(format!("{name}: {e}")),
        }
    }
    Err(format!(
        "Could not load {}. Put it next to etherlark.exe. ({})",
        names[0],
        errors.join("; ")
    ))
}

/// A raw pointer that may cross threads (the C libraries are thread-safe for our use).
#[derive(Clone, Copy)]
pub struct SendPtr(pub *mut std::ffi::c_void);
unsafe impl Send for SendPtr {}
unsafe impl Sync for SendPtr {}
