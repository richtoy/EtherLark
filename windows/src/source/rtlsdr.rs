//! RTL-SDR through rtlsdr.dll (librtlsdr; the RTL-SDR Blog build supports the V4).
//!
//! The library is normally linked statically (feature `static-sdr`, built by build.rs); the
//! DLL loader path remains for builds without it. Either way the functions end up in an
//! [`Api`] table of function pointers, so the rest of the code doesn't care which.
//! Reading uses `rtlsdr_read_async` (a ring of USB transfers kept queued by librtlsdr) on our
//! own thread. A `rtlsdr_read_sync` loop leaves a gap between transfers in which the dongle's
//! FIFO overflows: about 1–2 ms of samples were lost 20 times a second, enough to break any
//! symbol timing (LAB frames) even though the spectrum looked fine.

#[allow(unused_imports)]
use super::{IqBlock, SendPtr, Source, convert_u8, hw_freq, load_library, offer, refused};
use crate::settings::{FileFormat, SourceConfig};
use crossbeam_channel::Sender;
use parking_lot::Mutex;
use std::ffi::{CStr, c_char, c_int, c_void};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::thread::JoinHandle;

/// Opaque `rtlsdr_dev_t*` handle.
type Dev = *mut c_void;
/// `rtlsdr_read_async_cb_t`: called by librtlsdr with each filled transfer.
type ReadAsyncCb = unsafe extern "C" fn(*mut u8, u32, *mut c_void);

/// librtlsdr entry points as function pointers. `_lib` keeps a dynamically loaded DLL alive
/// for as long as the pointers are in use (None when statically linked).
struct Api {
    _lib: Option<libloading::Library>,
    get_device_count: unsafe extern "C" fn() -> u32,
    get_device_name: unsafe extern "C" fn(u32) -> *const c_char,
    open: unsafe extern "C" fn(*mut Dev, u32) -> c_int,
    close: unsafe extern "C" fn(Dev) -> c_int,
    set_center_freq: unsafe extern "C" fn(Dev, u32) -> c_int,
    set_freq_correction: unsafe extern "C" fn(Dev, c_int) -> c_int,
    get_tuner_gains: unsafe extern "C" fn(Dev, *mut c_int) -> c_int,
    set_tuner_gain: unsafe extern "C" fn(Dev, c_int) -> c_int,
    set_tuner_gain_mode: unsafe extern "C" fn(Dev, c_int) -> c_int,
    set_sample_rate: unsafe extern "C" fn(Dev, u32) -> c_int,
    set_agc_mode: unsafe extern "C" fn(Dev, c_int) -> c_int,
    set_direct_sampling: unsafe extern "C" fn(Dev, c_int) -> c_int,
    reset_buffer: unsafe extern "C" fn(Dev) -> c_int,
    read_async: unsafe extern "C" fn(Dev, ReadAsyncCb, *mut c_void, u32, u32) -> c_int,
    cancel_async: unsafe extern "C" fn(Dev) -> c_int,
    clear_halt: Option<unsafe extern "C" fn(Dev) -> c_int>,
    set_bias_tee: Option<unsafe extern "C" fn(Dev, c_int) -> c_int>,
    get_tuner_type: unsafe extern "C" fn(Dev) -> c_int,
}

#[cfg(feature = "static-sdr")]
mod linked {
    use std::ffi::{c_char, c_int, c_void};
    type Dev = *mut c_void;
    unsafe extern "C" {
        pub fn rtlsdr_get_device_count() -> u32;
        pub fn rtlsdr_get_device_name(i: u32) -> *const c_char;
        pub fn rtlsdr_open(d: *mut Dev, i: u32) -> c_int;
        pub fn rtlsdr_close(d: Dev) -> c_int;
        pub fn rtlsdr_set_center_freq(d: Dev, f: u32) -> c_int;
        pub fn rtlsdr_set_freq_correction(d: Dev, ppm: c_int) -> c_int;
        pub fn rtlsdr_get_tuner_gains(d: Dev, g: *mut c_int) -> c_int;
        pub fn rtlsdr_set_tuner_gain(d: Dev, g: c_int) -> c_int;
        pub fn rtlsdr_set_tuner_gain_mode(d: Dev, m: c_int) -> c_int;
        pub fn rtlsdr_set_sample_rate(d: Dev, r: u32) -> c_int;
        pub fn rtlsdr_set_agc_mode(d: Dev, on: c_int) -> c_int;
        pub fn rtlsdr_set_direct_sampling(d: Dev, on: c_int) -> c_int;
        pub fn rtlsdr_reset_buffer(d: Dev) -> c_int;
        pub fn rtlsdr_clear_halt(d: Dev) -> c_int;
        pub fn rtlsdr_read_async(
            d: Dev,
            cb: super::ReadAsyncCb,
            ctx: *mut c_void,
            buf_num: u32,
            buf_len: u32,
        ) -> c_int;
        pub fn rtlsdr_cancel_async(d: Dev) -> c_int;
        pub fn rtlsdr_set_bias_tee(d: Dev, on: c_int) -> c_int;
        pub fn rtlsdr_get_tuner_type(d: Dev) -> c_int;
    }
}

impl Api {
    #[cfg(feature = "static-sdr")]
    fn load() -> Result<Api, String> {
        use linked::*;
        Ok(Api {
            _lib: None,
            get_device_count: rtlsdr_get_device_count,
            get_device_name: rtlsdr_get_device_name,
            open: rtlsdr_open,
            close: rtlsdr_close,
            set_center_freq: rtlsdr_set_center_freq,
            set_freq_correction: rtlsdr_set_freq_correction,
            get_tuner_gains: rtlsdr_get_tuner_gains,
            set_tuner_gain: rtlsdr_set_tuner_gain,
            set_tuner_gain_mode: rtlsdr_set_tuner_gain_mode,
            set_sample_rate: rtlsdr_set_sample_rate,
            set_agc_mode: rtlsdr_set_agc_mode,
            set_direct_sampling: rtlsdr_set_direct_sampling,
            reset_buffer: rtlsdr_reset_buffer,
            clear_halt: Some(rtlsdr_clear_halt),
            read_async: rtlsdr_read_async,
            cancel_async: rtlsdr_cancel_async,
            set_bias_tee: Some(rtlsdr_set_bias_tee),
            get_tuner_type: rtlsdr_get_tuner_type,
        })
    }

    #[cfg(not(feature = "static-sdr"))]
    fn load() -> Result<Api, String> {
        let lib = load_library(&[
            "rtlsdr.dll",
            "librtlsdr.dll",
            "librtlsdr.so.0",
            "librtlsdr.so",
        ])?;
        unsafe {
            // sym!("name") looks up a NUL-terminated symbol and copies out the function
            // pointer; `?` returns a readable error if it's missing
            macro_rules! sym {
                ($name:literal) => {
                    *lib.get(concat!($name, "\0").as_bytes())
                        .map_err(|e| format!("rtlsdr.dll: missing {}: {e}", $name))?
                };
            }
            // only in this repository's version of the library
            let clear_halt = lib.get(b"rtlsdr_clear_halt\0").ok().map(|s| *s);
            let set_bias_tee = lib.get(b"rtlsdr_set_bias_tee\0").ok().map(|s| *s);
            Ok(Api {
                get_device_count: sym!("rtlsdr_get_device_count"),
                get_device_name: sym!("rtlsdr_get_device_name"),
                open: sym!("rtlsdr_open"),
                close: sym!("rtlsdr_close"),
                set_center_freq: sym!("rtlsdr_set_center_freq"),
                set_freq_correction: sym!("rtlsdr_set_freq_correction"),
                get_tuner_gains: sym!("rtlsdr_get_tuner_gains"),
                set_tuner_gain: sym!("rtlsdr_set_tuner_gain"),
                set_tuner_gain_mode: sym!("rtlsdr_set_tuner_gain_mode"),
                set_sample_rate: sym!("rtlsdr_set_sample_rate"),
                set_agc_mode: sym!("rtlsdr_set_agc_mode"),
                set_direct_sampling: sym!("rtlsdr_set_direct_sampling"),
                reset_buffer: sym!("rtlsdr_reset_buffer"),
                clear_halt,
                read_async: sym!("rtlsdr_read_async"),
                cancel_async: sym!("rtlsdr_cancel_async"),
                get_tuner_type: sym!("rtlsdr_get_tuner_type"),
                set_bias_tee,
                _lib: Some(lib),
            })
        }
    }
}

pub fn list_devices() -> Vec<String> {
    match Api::load() {
        Ok(api) => unsafe {
            let n = (api.get_device_count)();
            (0..n)
                .map(|i| {
                    let p = (api.get_device_name)(i);
                    if p.is_null() {
                        format!("Device {i}")
                    } else {
                        CStr::from_ptr(p).to_string_lossy().into_owned()
                    }
                })
                .collect()
        },
        Err(_) => Vec::new(),
    }
}

pub struct RtlSdrSource {
    /// Shared with the reader thread (Arc) so it can call read_async / cancel_async.
    api: Arc<Api>,
    dev: SendPtr,
    /// Last applied settings, to send only what changes in `apply`.
    cfg: SourceConfig,
    /// Supported tuner gains, tenths of dB.
    gains: Vec<i32>,
    /// Shared with the reader thread (see rtltcp.rs for the same pattern).
    running: Arc<AtomicBool>,
    freq: Arc<AtomicU64>,
    rate: Arc<AtomicU32>,
    thread: Option<JoinHandle<()>>,
    /// Where the samples go, kept to start the reader again after a rate change. The reader
    /// empties it when the device is lost: the engine notices that by the channel closing.
    tx: Arc<Mutex<Option<Sender<IqBlock>>>>,
    name: String,
    tuner: i32,
    /// The reader thread didn't end: the library is still at work with the device, so nothing may
    /// touch or close it any more.
    stuck: bool,
    warning: Option<String>,
}

impl RtlSdrSource {
    pub fn open(cfg: &SourceConfig) -> Result<Self, String> {
        let api = Arc::new(Api::load()?);
        let mut dev: Dev = std::ptr::null_mut();
        unsafe {
            let n = (api.get_device_count)();
            if n == 0 {
                return Err(
                    "No RTL-SDR found. Is it plugged in, with the WinUSB driver installed (Zadig)?"
                        .into(),
                );
            }
            let idx = cfg.rtl_device_index.min(n - 1);
            let r = (api.open)(&mut dev, idx);
            if r < 0 || dev.is_null() {
                return Err(format!(
                    "Could not open the RTL-SDR (error {r}). Is another program using it?"
                ));
            }
            let name = {
                let p = (api.get_device_name)(idx);
                if p.is_null() {
                    "RTL-SDR".into()
                } else {
                    CStr::from_ptr(p).to_string_lossy().into_owned()
                }
            };
            // C idiom: call once with NULL to get the count, then again with a buffer
            let n_gains = (api.get_tuner_gains)(dev, std::ptr::null_mut());
            let mut gains = vec![0 as c_int; n_gains.max(0) as usize];
            if n_gains > 0 {
                (api.get_tuner_gains)(dev, gains.as_mut_ptr());
            }
            let tuner = (api.get_tuner_type)(dev);
            let mut s = Self {
                api,
                dev: SendPtr(dev),
                cfg: cfg.clone(),
                gains: gains.into_iter().collect(),
                running: Arc::new(AtomicBool::new(false)),
                freq: Arc::new(AtomicU64::new(hw_freq(cfg))),
                rate: Arc::new(AtomicU32::new(cfg.sample_rate)),
                thread: None,
                tx: Arc::new(Mutex::new(None)),
                name,
                tuner,
                stuck: false,
                warning: None,
            };
            s.warning = s.apply_all(cfg).err();
            Ok(s)
        }
    }

    /// Sends every setting. An error names what the device refused.
    fn apply_all(&mut self, cfg: &SourceConfig) -> Result<(), String> {
        let mut no = Vec::new();
        self.set_rate(cfg, &mut no);
        self.set_direct_sampling(cfg);
        self.set_freq(cfg, &mut no);
        if cfg.ppm != 0 {
            unsafe { (self.api.set_freq_correction)(self.dev.0, cfg.ppm) };
        }
        self.cfg.ppm = cfg.ppm;
        self.set_agc(cfg, &mut no);
        self.set_gain(cfg, &mut no);
        self.set_bias_tee(cfg);
        refused("RTL-SDR", &no)
    }

    // Each of these sets one thing, keeps in `self.cfg` what was asked, and adds what the radio
    // refused to `no`. Only a refused frequency is not kept, so that the next change sends it again.
    // The library reports errors as negative numbers.

    fn set_rate(&mut self, cfg: &SourceConfig, no: &mut Vec<String>) {
        let r = unsafe { (self.api.set_sample_rate)(self.dev.0, cfg.sample_rate) };
        self.cfg.sample_rate = cfg.sample_rate;
        if r < 0 {
            no.push(format!("sample rate {} (error {r})", cfg.sample_rate));
        } else {
            self.rate.store(cfg.sample_rate, Ordering::Relaxed);
        }
    }

    /// The frequency has to follow. The library sets the one it had here, which is none at first, so
    /// its answer says nothing.
    fn set_direct_sampling(&mut self, cfg: &SourceConfig) {
        unsafe { (self.api.set_direct_sampling)(self.dev.0, cfg.rtl_direct_sampling as c_int) };
        self.cfg.rtl_direct_sampling = cfg.rtl_direct_sampling;
    }

    fn set_freq(&mut self, cfg: &SourceConfig, no: &mut Vec<String>) {
        let f = hw_freq(cfg);
        let r = unsafe { (self.api.set_center_freq)(self.dev.0, f as u32) };
        if r < 0 {
            no.push(format!("frequency {:.3} MHz (error {r})", f as f64 / 1e6));
            // what it has now isn't certain: no setting equals this, so the next change sends it again
            self.cfg.frequency = 1 << 62;
        } else {
            (self.cfg.frequency, self.cfg.freq_offset) = (cfg.frequency, cfg.freq_offset);
            self.freq.store(f, Ordering::Relaxed);
        }
    }

    fn set_agc(&mut self, cfg: &SourceConfig, no: &mut Vec<String>) {
        let r = unsafe { (self.api.set_agc_mode)(self.dev.0, cfg.rtl_agc as c_int) };
        self.cfg.rtl_agc = cfg.rtl_agc;
        if r < 0 {
            no.push(format!("RTL AGC {} (error {r})", if cfg.rtl_agc { "on" } else { "off" }));
        }
    }

    /// Automatic or manual, and then how much.
    fn set_gain(&mut self, cfg: &SourceConfig, no: &mut Vec<String>) {
        let gain = self.nearest_gain(cfg.rtl_gain);
        let r = unsafe {
            let r = (self.api.set_tuner_gain_mode)(self.dev.0, cfg.rtl_manual_gain as c_int);
            if cfg.rtl_manual_gain { r.min((self.api.set_tuner_gain)(self.dev.0, gain)) } else { r }
        };
        self.cfg.rtl_manual_gain = cfg.rtl_manual_gain;
        self.cfg.rtl_gain = cfg.rtl_gain;
        // direct sampling goes past the tuner, which is switched off and takes no gain
        if r < 0 && cfg.rtl_direct_sampling == 0 {
            no.push(if cfg.rtl_manual_gain {
                format!("gain {:.1} dB (error {r})", gain as f32 / 10.0)
            } else {
                format!("automatic gain (error {r})")
            });
        }
    }

    fn set_bias_tee(&mut self, cfg: &SourceConfig) {
        if let Some(f) = self.api.set_bias_tee {
            unsafe { f(self.dev.0, cfg.rtl_bias_tee as c_int) };
        }
        self.cfg.rtl_bias_tee = cfg.rtl_bias_tee;
    }

    fn nearest_gain(&self, g: i32) -> i32 {
        self.gains
            .iter()
            .copied()
            .min_by_key(|x| (x - g).abs())
            .unwrap_or(g)
    }

    /// Starts the reader thread, which sends the samples to `self.tx`.
    fn start_reader(&mut self) -> Result<(), String> {
        let keep = self.tx.clone();
        let Some(tx) = keep.lock().clone() else { return Ok(()) };
        let api = self.api.clone();
        let dev = SendPtr(self.dev.0);
        let running = self.running.clone();
        let freq = self.freq.clone();
        let rate = self.rate.clone();
        let low_latency = self.cfg.low_latency;
        running.store(true, Ordering::SeqCst);
        unsafe {
            // a transfer that broke earlier can leave the endpoint halted
            if let Some(f) = api.clear_halt {
                f(dev.0);
            }
            (api.reset_buffer)(dev.0);
        }
        self.thread = Some(
            std::thread::Builder::new()
                .name("rtlsdr-rx".into())
                .spawn(move || {
                    let dev = dev;
                    let r = rate.load(Ordering::Relaxed);
                    // ~20 transfers per second, a multiple of 16 KiB; 12 queued = about 0.6 s of slack.
                    // Low latency (SA sweeps): ~100 per second, so a retune shows up within ~10 ms
                    let per_s = if low_latency { 100 } else { 20 };
                    let len = ((r as usize * 2 / per_s) / 16384).clamp(1, 32) * 16384;
                    // more transfers in flight give the short ones the same slack (~0.3 s);
                    // latency depends only on the transfer length
                    let bufs = if low_latency { 32 } else { 12 };
                    let ctx = RxCtx {
                        tx,
                        freq,
                        rate,
                        running: running.clone(),
                        api: api.clone(),
                        dev: dev.0,
                        gap: AtomicBool::new(false),
                    };
                    // blocks until cancel_async (stop) or a USB error (device gone)
                    unsafe {
                        (api.read_async)(
                            dev.0,
                            rx_callback,
                            &ctx as *const RxCtx as *mut c_void,
                            bufs,
                            len as u32,
                        );
                    }
                    // still wanted: the device is gone
                    if running.swap(false, Ordering::SeqCst) {
                        *keep.lock() = None;
                    }
                })
                .map_err(|e| e.to_string())?,
        );
        Ok(())
    }

    /// Ends the reader thread. False if it doesn't end: then the device can't be used any more.
    fn stop_reader(&mut self) -> bool {
        if self.stuck {
            return false;
        }
        self.running.store(false, Ordering::SeqCst);
        let Some(t) = self.thread.take() else { return true };
        // cancel until the thread ends: a cancel that lands just before read_async has
        // started would otherwise be missed and leave it blocked (give up after ~2 s)
        for _ in 0..200 {
            unsafe {
                (self.api.cancel_async)(self.dev.0);
            }
            if t.is_finished() {
                let _ = t.join();
                return true;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        self.stuck = true;
        false
    }
}

/// What the async callback needs; lives on the reader thread's stack while read_async runs.
struct RxCtx {
    tx: Sender<IqBlock>,
    freq: Arc<AtomicU64>,
    rate: Arc<AtomicU32>,
    running: Arc<AtomicBool>,
    api: Arc<Api>,
    dev: Dev,
    /// see [`offer`]
    gap: AtomicBool,
}

/// librtlsdr calls this on its event thread with each filled transfer (the buffer is only
/// valid during the call, so it is copied out).
unsafe extern "C" fn rx_callback(buf: *mut u8, len: u32, ctx: *mut c_void) {
    let c = unsafe { &*(ctx as *const RxCtx) };
    if !c.running.load(Ordering::Relaxed) || buf.is_null() || len == 0 {
        return;
    }
    let raw = unsafe { std::slice::from_raw_parts(buf, len as usize) }.to_vec();
    let mut samples = Vec::new();
    convert_u8(&raw, &mut samples);
    let blk = IqBlock {
        samples,
        raw,
        frequency: c.freq.load(Ordering::Relaxed),
        rate: c.rate.load(Ordering::Relaxed),
        jumped: false,
        lost: false,
    };
    if !offer(&c.tx, blk, &c.gap) {
        // receiver gone: end streaming
        c.running.store(false, Ordering::SeqCst);
        unsafe { (c.api.cancel_async)(c.dev) };
    }
}

impl Source for RtlSdrSource {
    fn start(&mut self, tx: Sender<IqBlock>) -> Result<(), String> {
        *self.tx.lock() = Some(tx);
        self.start_reader()
    }

    fn stop(&mut self) {
        self.stop_reader();
        *self.tx.lock() = None;
    }

    fn apply(&mut self, cfg: &SourceConfig) -> Result<(), String> {
        let old = self.cfg.clone();
        // A new rate needs an empty USB buffer. Emptying it under a running transfer can break
        // that transfer, and on Windows the device then stays silent until it is plugged in again:
        // so stop reading, change, and read on.
        let restart = cfg.sample_rate != old.sample_rate && self.thread.is_some();
        if self.stuck || restart && !self.stop_reader() {
            *self.tx.lock() = None;
            return Err("The RTL-SDR doesn't respond. Unplug it and plug it in again.".into());
        }
        let mut no = Vec::new();
        if cfg.sample_rate != old.sample_rate {
            self.set_rate(cfg, &mut no);
        }
        let direct = cfg.rtl_direct_sampling != old.rtl_direct_sampling;
        if direct {
            self.set_direct_sampling(cfg);
        }
        if direct || hw_freq(cfg) != hw_freq(&old) {
            self.set_freq(cfg, &mut no);
        }
        if cfg.ppm != old.ppm {
            unsafe { (self.api.set_freq_correction)(self.dev.0, cfg.ppm) };
            self.cfg.ppm = cfg.ppm;
        }
        if cfg.rtl_agc != old.rtl_agc {
            self.set_agc(cfg, &mut no);
        }
        if cfg.rtl_manual_gain != old.rtl_manual_gain || cfg.rtl_manual_gain && cfg.rtl_gain != old.rtl_gain {
            self.set_gain(cfg, &mut no);
        }
        if cfg.rtl_bias_tee != old.rtl_bias_tee {
            self.set_bias_tee(cfg);
        }
        self.cfg.low_latency = cfg.low_latency;
        if restart {
            self.start_reader()?;
        }
        refused("RTL-SDR", &no)
    }

    fn warning(&mut self) -> Option<String> {
        self.warning.take()
    }

    fn raw_format(&self) -> FileFormat {
        FileFormat::Cu8
    }

    fn description(&self) -> String {
        let tuner = match self.tuner {
            1 => "E4000",
            2 => "FC0012",
            3 => "FC0013",
            4 => "FC2580",
            5 => "R820T",
            6 => "R828D",
            _ => "unknown tuner",
        };
        format!("{} ({tuner})", self.name)
    }

    fn gains(&self) -> Vec<i32> {
        self.gains.clone()
    }
}

impl Drop for RtlSdrSource {
    fn drop(&mut self) {
        self.stop();
        if self.stuck {
            // closing would wait for that thread for ever, or free what it still uses
            crate::log_line("the RTL-SDR's reader didn't end: left open");
            return;
        }
        unsafe {
            (self.api.close)(self.dev.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crossbeam_channel::Receiver;
    use std::time::{Duration, Instant};

    /// Samples per second arriving during `s` seconds, and whether the stream is still open.
    fn arriving(rx: &Receiver<IqBlock>, s: f64) -> (f64, bool) {
        let t0 = Instant::now();
        let (mut n, mut open) = (0, true);
        while t0.elapsed().as_secs_f64() < s {
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(b) => n += b.samples.len(),
                Err(crossbeam_channel::RecvTimeoutError::Disconnected) => {
                    open = false;
                    break;
                }
                Err(_) => {}
            }
        }
        (n as f64 / s, open)
    }

    /// Needs an RTL-SDR. Changes the sample rate again and again while streaming, like the airband
    /// watch and Listen do. With RTL_OLD=1 it does so the way versions up to 1.0.1 did.
    ///
    ///     cargo test --release rtl_rate_changes -- --ignored --nocapture
    #[test]
    #[ignore]
    fn rtl_rate_changes() {
        let old = std::env::var_os("RTL_OLD").is_some();
        let mut cfg = SourceConfig { sample_rate: 2_048_000, frequency: 125_000_000, ppm: 5, ..Default::default() };
        let mut s = RtlSdrSource::open(&cfg).expect("an RTL-SDR that no other program uses");
        let (tx, rx) = crossbeam_channel::unbounded();
        s.start(tx).unwrap();
        let (n, open) = arriving(&rx, 1.5);
        println!("start: {n:.0} samples/s, open: {open}");
        assert!(n > 1e6 && open, "no samples from the start");
        let mut broken = None;
        for k in 1..=40 {
            cfg.sample_rate = if k % 2 == 1 { 2_400_000 } else { 2_048_000 };
            cfg.frequency = 118_000_000 + k * 400_000;
            if old {
                unsafe {
                    (s.api.set_sample_rate)(s.dev.0, cfg.sample_rate);
                    (s.api.reset_buffer)(s.dev.0);
                    (s.api.set_center_freq)(s.dev.0, cfg.frequency as u32);
                }
            } else {
                s.apply(&cfg).unwrap();
            }
            let t0 = Instant::now();
            while rx.try_recv().is_ok() {}
            let (n, open) = arriving(&rx, 0.8);
            println!("change {k}: {n:.0} samples/s, open: {open}, {:.2} s", t0.elapsed().as_secs_f64());
            if n < 0.7 * cfg.sample_rate as f64 || !open {
                broken = Some(k);
                break;
            }
        }
        drop(s);
        // can the app recover by itself?
        for attempt in 1..=3 {
            let (tx, rx) = crossbeam_channel::unbounded();
            match RtlSdrSource::open(&cfg).and_then(|mut s| s.start(tx).map(|_| s)) {
                Ok(s) => {
                    println!("opened again, attempt {attempt}: {:?}", arriving(&rx, 1.5));
                    drop(s);
                }
                Err(e) => println!("opened again, attempt {attempt}: {e}"),
            }
        }
        assert_eq!(broken, None, "the stream broke at this change");
    }
}
