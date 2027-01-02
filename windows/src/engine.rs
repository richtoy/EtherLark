//! The processing thread: runs the source, computes the spectrum, records, demodulates (analog,
//! FM stereo + RDS, DAB+) and feeds the audio output. The UI talks to it through commands and
//! reads a shared status.
//!
//! Threads and data flow:
//!
//! ```text
//!  SDR driver thread ──IqBlock──▶ engine thread ──[f32;2] audio──▶ AudioShared ring ──▶ cpal callback
//!        (source/*)   bounded(64)   (Worker::run)                    (audio.rs)
//!                                       │  ▲
//!                         Arc<Mutex<Status>>  Cmd channel (bounded 256)
//!                                       ▼  │
//!                                   UI thread (app.rs, egui)
//! ```
//!
//! * The UI never touches DSP state directly. It sends [`Cmd`] values and, every frame, locks
//!   [`Status`] briefly to copy out what it needs (spectrum frames, RDS, DAB state...).
//! * The engine only holds the `Status` lock for short copy-in sections and never while doing
//!   DSP, so the UI can't stall the signal path and vice versa.
//! * Engine-only state lives in [`Worker`], owned by the engine thread, so it needs no locking.

use crate::audio::AudioShared;
use crate::dab::model::DabState;
use crate::dab::receiver::{DabReceiver, INPUT_RATE as DAB_RATE};
use crate::dsp::C32;
use crate::dsp::demod::Demod;
use crate::dsp::lab::{LabAnalyzer, LabParams, LabStatus};
use crate::dsp::resampler::Channelizer;
use crate::dsp::spectrum::SpectrumProcessor;
use crate::freeze::{Ring, Tuning};
use crate::rds::{RdsDecoder, RdsStation};
use crate::settings::{FileFormat, Mode, SourceConfig};
use crate::source::{self, IqBlock, Source, file::Playback};
use crossbeam_channel::{Receiver, RecvTimeoutError, Sender, bounded};
use parking_lot::Mutex;
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Everything the demodulation path needs to know; sent as a whole on every change.
#[derive(Clone, Debug)]
pub struct DemodParams {
    pub mode: Mode,
    pub width: u32,
    /// displayed channel frequency (Hz)
    pub channel_freq: u64,
    pub stereo: bool,
    pub deemphasis_us: f32,
    pub rds: bool,
}

/// Commands from the UI to the engine thread (processed in order, between IQ blocks).
pub enum Cmd {
    /// Open and start a source (stops any running one first).
    Start(SourceConfig),
    Stop,
    /// The app closes: stop, tell the sender when everything is safe, and end the thread.
    Exit(Sender<()>),
    /// Apply changed settings (frequency, gain...) to the running source without restarting.
    Source(SourceConfig),
    Demod(DemodParams),
    Display {
        fft_size: usize,
        averaging: usize,
        frame_rate: u32,
    },
    Squelch {
        enabled: bool,
        db: f32,
    },
    /// Write raw IQ to `path`; stop after `stop_bytes`/`stop_secs` if non-zero.
    StartRecording {
        path: String,
        only_squelch: bool,
        stop_bytes: u64,
        stop_secs: u64,
    },
    StopRecording,
    /// Play this DAB service id.
    DabSelect(u32),
    /// Ensemble id → last chosen service, so the decoder can auto-select on a known ensemble.
    DabRemembered(HashMap<String, u32>),
    /// Compute the MPX spectrum (costs CPU, so only while that view is open).
    MpxView(bool),
    /// LAB mode analyser settings.
    Lab(LabParams),
    /// Clear LAB counters and decoded frames.
    LabReset,
    /// WIFI / BT mode settings (channel, scan, threshold).
    Wireless(crate::wireless::WirelessParams),
    /// Clear the WIFI / BT tables.
    WirelessReset,
    /// SA (spectrum analyser) mode settings.
    Analyzer(crate::sa::SaParams),
    /// CATV mode: sweep / probe / lock / stop.
    Catv(crate::catv::Action),
    /// ADS-B mode: where the antenna is (degrees), if known.
    AdsbHome(Option<(f64, f64)>),
    /// SLOW mode settings.
    Slow(crate::slow::SlowConfig),
    /// Zigbee band of ISM: channel, and how long to stay when taking all in turn.
    Zigbee(u8, Duration),
    /// ADS-B / AIS / PAGER / ISM (with Zigbee) / BALLOON / SLOW: forget everything received.
    DecoderReset,
}

/// One FFT line for the spectrum/waterfall. The UI drains these from `Status::frames`.
pub struct SpectrumFrame {
    /// Power per bin in dBFS, lowest frequency first.
    pub db: Vec<f32>,
    /// displayed centre frequency and sample rate of this frame
    pub center: f64,
    pub rate: f64,
    /// false for the partial frames of an analyser sweep (plot only, no waterfall row)
    pub complete: bool,
}

#[derive(Clone, Debug, Default)]
pub struct RecordingInfo {
    pub path: String,
    pub bytes: u64,
    pub seconds: f64,
    pub format: Option<FileFormat>,
}

/// WFM pilot/stereo/RDS-carrier figures, refreshed every 0.5 s.
#[derive(Clone, Debug, Default)]
pub struct FmStats {
    pub active: bool,
    pub pilot_db: f32,
    pub pilot_locked: bool,
    pub stereo: bool,
    pub deviation_khz: f32,
    pub pll_hz: f64,
    pub rds_level: f32,
    pub costas_lock: f32,
}

/// RDS decoder quality figures, refreshed every 0.5 s.
#[derive(Clone, Debug, Default)]
pub struct RdsStats {
    pub synced: bool,
    pub bler: f32,
    pub bler_history: Vec<f32>,
    pub groups_per_sec: f32,
    pub groups_total: u64,
    pub blocks_ok: u64,
    pub blocks_corrected: u64,
    pub blocks_failed: u64,
    pub symbols: Vec<f32>,
}

/// Shared engine → UI state, behind `Arc<Mutex<Status>>`. The engine writes, the UI reads
/// (and takes `frames` / `recording_finished`). Lock briefly; copy out, don't hold.
#[derive(Default)]
pub struct Status {
    pub running: bool,
    pub error: Option<String>,
    /// Human-readable source name, e.g. "HackRF One 0000000000…".
    pub description: String,
    /// Gain steps the device supports (RTL-SDR tenths of dB).
    pub gains: Vec<i32>,
    /// Spectrum frames not yet consumed by the UI; capped at 16 (oldest dropped).
    pub frames: VecDeque<SpectrumFrame>,
    pub channel_db: f32,
    pub squelch_open: bool,
    pub recording: Option<RecordingInfo>,
    pub recording_finished: Option<RecordingInfo>,
    /// Why a recording broke off (taken by the UI). Not in `error`, which is about the source.
    pub recording_error: Option<String>,
    /// Processing time / signal time: 1.0 means the engine just keeps up.
    pub load: f32,
    pub sample_rate: u32,
    /// Frequency the hardware is actually tuned to (centre of the spectrum, before offset).
    pub hw_frequency: u64,
    /// Some((freq, rate)) for sources that can't retune (IQ files).
    pub fixed_tuning: Option<(u64, u32)>,
    /// Pause, jump and loop, while an IQ file plays.
    pub playback: Option<Arc<Playback>>,
    pub fm: FmStats,
    pub mpx_spectrum: Vec<f32>,
    /// LAB mode analysis, refreshed about 10 times a second while LAB is on.
    pub lab: Option<LabStatus>,
    /// WIFI / BT mode tables, refreshed 4 times a second by the wireless thread. Each decoder
    /// thread gets a new one, so one that is ending can't write into the next mode's tables.
    pub wireless: crate::wireless::Shared,
    /// SA mode: what the analyser is doing, and the latest zero-span trace
    pub sa_info: Option<crate::sa::SaInfo>,
    pub sa_time: Option<crate::sa::TimeTrace>,
    /// CATV mode: sweep, carriers, probe and lock results (written by the controller and
    /// the catv analysis thread)
    pub catv: Option<crate::catv::CatvStatus>,
    /// ADS-B mode: the aircraft, twice a second
    pub adsb: Option<crate::adsb::AdsbStatus>,
    /// AIS mode: the ships, twice a second
    pub ais: Option<crate::ais::AisStatus>,
    /// PAGER mode: the messages
    pub pager: Option<crate::pager::PagerStatus>,
    /// BALLOON mode
    pub balloon: Option<crate::sonde::SondeStatus>,
    /// ISM mode: what the three decoders heard
    pub ism: Option<crate::ism::IsmStatus>,
    /// Zigbee band of ISM: networks, devices and packets
    pub zigbee: Option<crate::zigbee::ZigbeeStatus>,
    /// SLOW mode: waterfall, line and phase
    pub slow: Option<crate::slow::SlowStatus>,
    /// Snapshot of the RDS station state; None until a PI has been decoded.
    pub rds: Option<RdsStation>,
    pub rds_stats: RdsStats,
    pub dab: Option<DabState>,
    pub dab_remembered: HashMap<String, u32>,
    pub dab_error: Option<String>,
    /// Mean input power in dBFS (clipping check / DAB diagnostics).
    pub input_level_db: f32,
    /// How often the engine fell behind and dropped queued IQ blocks.
    pub overflow_blocks: u64,
}

/// The UI's handle to the engine thread.
pub struct Engine {
    pub tx: Sender<Cmd>,
    pub status: Arc<Mutex<Status>>,
    /// the last moments of the signal, for the Microscope
    pub ring: Arc<Mutex<Ring>>,
}

impl Engine {
    /// Starts the engine thread. `repaint` asks egui to redraw (called after status updates),
    /// so the UI only redraws when there's something new.
    pub fn spawn(audio: Arc<AudioShared>, repaint: impl Fn() + Send + 'static) -> Engine {
        let (tx, rx) = bounded::<Cmd>(256);
        let status = Arc::new(Mutex::new(Status::default()));
        let st = status.clone();
        let ring = Arc::new(Mutex::new(Ring::default()));
        let kept = ring.clone();
        std::thread::Builder::new()
            .name("engine".into())
            .spawn(move || {
                let mut w = Worker::new(rx, st, audio, Box::new(repaint));
                w.ring = kept;
                w.run();
            })
            .expect("engine thread");
        Engine { tx, status, ring }
    }
    pub fn send(&self, c: Cmd) {
        let _ = self.tx.send(c);
    }
    /// Stops the engine and waits until the recording is on the disk and the radio is closed, but
    /// not longer than `limit`. False if it took longer.
    pub fn close(&self, limit: Duration) -> bool {
        let (done, closed) = bounded(1);
        self.tx.send_timeout(Cmd::Exit(done), limit).is_ok() && closed.recv_timeout(limit).is_ok()
    }
}

/// An IQ recording in progress. Writes the source's raw bytes (not converted floats), so a
/// recording plays back exactly like the original stream.
struct Recorder {
    file: std::io::BufWriter<std::fs::File>,
    info: RecordingInfo,
    only_squelch: bool,
    stop_bytes: u64,
    stop_secs: u64,
    rate: u32,
}

/// State owned by the engine thread (no locks needed).
struct Worker {
    rx: Receiver<Cmd>,
    status: Arc<Mutex<Status>>,
    audio: Arc<AudioShared>,
    repaint: Box<dyn Fn() + Send>,
    /// see [`Engine::ring`]
    ring: Arc<Mutex<Ring>>,
    /// The running SDR/file/network source, as a trait object (see source/mod.rs).
    source: Option<Box<dyn Source>>,
    /// Receiving end of the source's IQ channel. Disconnected = the source died.
    iq_rx: Option<Receiver<IqBlock>>,
    cfg: SourceConfig,
    /// the frequency the UI last asked for (`cfg.frequency` also follows scans and sweeps)
    asked_frequency: u64,
    demod_params: DemodParams,
    demod: Demod,
    /// Built lazily for the current (input rate, mode); rebuilt when `chan_key` changes.
    channelizer: Option<Channelizer>,
    /// LAB analyser (created on first use in LAB mode) and its settings
    lab: Option<LabAnalyzer>,
    lab_params: Option<LabParams>,
    lab_published: Instant,
    /// WIFI / BT decoder thread (created on entering those modes), its settings, and the
    /// channel scan: dwell periods so far and when the current one began
    wireless: Option<crate::wireless::Worker>,
    wl_params: Option<crate::wireless::WirelessParams>,
    wl_step: usize,
    wl_since: Instant,
    chan_key: (u32, Mode),
    /// SA mode analyser (created on first block in SA mode) and its settings
    sa: Option<crate::sa::Analyzer>,
    sa_params: Option<crate::sa::SaParams>,
    /// CATV mode controller (created on entering CATV, dropped on leaving); it owns the tuning
    /// while it sweeps, probes or locks
    catv: Option<crate::catv::Controller>,
    /// overflow count at the previous block, to tell the CATV capture about dropped blocks
    catv_overflows: u64,
    /// a frequency it asked for that the radio refused, to try again
    catv_retry: Option<u64>,
    /// ADS-B and PAGER decoders (created on the first block in those modes)
    adsb: Option<crate::adsb::Receiver>,
    adsb_home: Option<(f64, f64)>,
    ais: Option<crate::ais::Receiver>,
    pager: Option<crate::pager::Receiver>,
    ism: Option<crate::ism::Receiver>,
    /// Zigbee decoder; its channel and the time for each step; steps done, and when the present one began
    zigbee: Option<crate::zigbee::Receiver>,
    zb_channel: (u8, Duration),
    zb_step: usize,
    zb_since: Instant,
    balloon: Option<crate::sonde::Receiver>,
    slow: Option<crate::slow::Receiver>,
    slow_cfg: crate::slow::SlowConfig,
    /// Created lazily in WFM when RDS is on; dropped (= reset) on station change.
    rds: Option<RdsDecoder>,
    dab: DabReceiver,
    spectrum: SpectrumProcessor,
    frame_rate: u32,
    /// The newest `spectrum.size` IQ samples (blocks may be smaller than the FFT).
    fft_tail: Vec<C32>,
    /// Samples since the last spectrum frame; a frame is made every rate/frame_rate samples.
    since_frame: usize,
    /// (enabled, threshold dB).
    squelch: (bool, f32),
    squelch_open: bool,
    /// Channel power from the latest spectrum, for squelch and the level meter.
    channel_db: f32,
    recorder: Option<Recorder>,
    /// Channelizer output (baseband at the mode's rate), reused each block.
    bb: Vec<C32>,
    /// Demodulator output for the current block, reused each block.
    audio_buf: Vec<[f32; 2]>,
    /// Processing time and signal time accumulated over the 0.5 s stats period.
    load_acc: f64,
    time_acc: f64,
    last_stat: Instant,
    /// RDS group total at the previous stats tick (for groups per second).
    rds_last_groups: u64,
    /// BLER per 0.5 s tick, last 120 (one minute) for the history graph.
    bler_history: Vec<f32>,
    mpx_view: bool,
    mpx_spec: SpectrumProcessor,
    /// Recent MPX samples as complex (imag 0) for the MPX FFT; at most 2× its size.
    mpx_tail: Vec<C32>,
    /// `dab.state_serial` last copied into Status; avoids cloning unchanged DAB state.
    dab_published: u64,
}

impl Worker {
    fn new(
        rx: Receiver<Cmd>,
        status: Arc<Mutex<Status>>,
        audio: Arc<AudioShared>,
        repaint: Box<dyn Fn() + Send>,
    ) -> Self {
        Self {
            rx,
            status,
            audio,
            repaint,
            ring: Default::default(),
            source: None,
            iq_rx: None,
            cfg: SourceConfig::default(),
            asked_frequency: 0,
            demod_params: DemodParams {
                mode: Mode::Off,
                width: 0,
                channel_freq: 0,
                stereo: true,
                deemphasis_us: 50.0,
                rds: true,
            },
            demod: Demod::Off,
            channelizer: None,
            lab: None,
            lab_params: None,
            lab_published: Instant::now(),
            wireless: None,
            wl_params: None,
            wl_step: 0,
            wl_since: Instant::now(),
            chan_key: (0, Mode::Off),
            sa: None,
            sa_params: None,
            catv: None,
            catv_overflows: 0,
            catv_retry: None,
            adsb: None,
            adsb_home: None,
            ais: None,
            pager: None,
            ism: None,
            zigbee: None,
            zb_channel: (crate::zigbee::ALL, Duration::from_secs(2)),
            zb_step: 0,
            zb_since: Instant::now(),
            balloon: None,
            slow: None,
            slow_cfg: Default::default(),
            rds: None,
            dab: DabReceiver::new(),
            spectrum: SpectrumProcessor::new(8192, 3),
            frame_rate: 30,
            fft_tail: Vec::new(),
            since_frame: 0,
            squelch: (false, -80.0),
            squelch_open: true,
            channel_db: -150.0,
            recorder: None,
            bb: Vec::new(),
            audio_buf: Vec::new(),
            load_acc: 0.0,
            time_acc: 0.0,
            last_stat: Instant::now(),
            rds_last_groups: 0,
            bler_history: Vec::new(),
            mpx_view: false,
            mpx_spec: SpectrumProcessor::new(2048, 4),
            mpx_tail: Vec::new(),
            dab_published: u64::MAX,
        }
    }

    /// Main loop: drain commands, then process one IQ block.
    fn run(&mut self) {
        // since when a running RTL-SDR sends nothing
        let mut silent: Option<Instant> = None;
        loop {
            // commands. With a source running, poll without blocking so IQ keeps flowing;
            // when idle, block up to 200 ms waiting for a command. A closed channel (the UI
            // dropped the Engine) ends the thread.
            loop {
                let cmd = if self.source.is_some() {
                    match self.rx.try_recv() {
                        Ok(c) => c,
                        Err(crossbeam_channel::TryRecvError::Empty) => break,
                        Err(_) => return,
                    }
                } else {
                    match self.rx.recv_timeout(Duration::from_millis(200)) {
                        Ok(c) => c,
                        Err(RecvTimeoutError::Timeout) => break,
                        Err(_) => return,
                    }
                };
                let exit = matches!(cmd, Cmd::Exit(_));
                self.handle(cmd);
                if exit {
                    return;
                }
            }
            // Receiver clone is cheap (an Arc); it avoids borrowing self while process() runs
            let Some(iq_rx) = self.iq_rx.clone() else {
                continue;
            };
            match iq_rx.recv_timeout(Duration::from_millis(100)) {
                Ok(blk) => {
                    silent = None;
                    let backlog = iq_rx.len();
                    if blk.lost {
                        // the driver found the channel full and threw blocks away
                        self.status.lock().overflow_blocks += 1;
                        self.ring.lock().clear();
                    }
                    // a web receiver's come in bursts after a pause of the network, and all count
                    if backlog > 30 && self.cfg.kind != crate::settings::SourceKind::Kiwi {
                        // we are behind: drop old blocks rather than lag further
                        for _ in 0..backlog - 4 {
                            let _ = iq_rx.try_recv();
                        }
                        self.status.lock().overflow_blocks += 1;
                        self.ring.lock().clear();
                    }
                    self.process(blk);
                }
                Err(RecvTimeoutError::Timeout) => {
                    // it streams all the time, so silence is a fault that it doesn't report. The
                    // app then opens it again.
                    if self.cfg.kind == crate::settings::SourceKind::RtlSdr
                        && silent.get_or_insert_with(Instant::now).elapsed() > Duration::from_secs(3)
                    {
                        silent = None;
                        self.stop_source();
                        self.status.lock().error = Some("The source stopped (the RTL-SDR sends no data).".into());
                        (self.repaint)();
                    }
                }
                Err(RecvTimeoutError::Disconnected) => {
                    silent = None;
                    let why = self.source.as_ref().and_then(|s| s.refused());
                    self.stop_source();
                    let mut st = self.status.lock();
                    st.error = Some(why.unwrap_or_else(|| {
                        "The source stopped (unplugged, end of file or connection lost).".into()
                    }));
                    drop(st);
                    (self.repaint)();
                }
            }
        }
    }

    fn handle(&mut self, cmd: Cmd) {
        match cmd {
            Cmd::Start(cfg) => {
                self.stop_source();
                self.ring.lock().clear();
                self.cfg = cfg.clone();
                self.asked_frequency = cfg.frequency;
                match source::open(&cfg) {
                    Ok(mut src) => {
                        // up to 64 blocks of buffering between driver and engine
                        let (tx, rx) = bounded::<IqBlock>(64);
                        match src.start(tx) {
                            Ok(()) => {
                                let mut st = self.status.lock();
                                st.running = true;
                                st.error = src.warning();
                                st.description = src.description();
                                st.gains = src.gains();
                                st.fixed_tuning = src.fixed_tuning();
                                st.playback = src.playback();
                                drop(st);
                                self.source = Some(src);
                                self.iq_rx = Some(rx);
                                self.audio.clear();
                            }
                            Err(e) => self.status.lock().error = Some(e),
                        }
                    }
                    Err(e) => {
                        let mut st = self.status.lock();
                        st.error = Some(e);
                        st.running = false;
                    }
                }
                (self.repaint)();
            }
            Cmd::Stop => {
                self.stop_source();
                (self.repaint)();
            }
            Cmd::Exit(done) => {
                self.stop_source();
                let _ = done.send(());
            }
            Cmd::Source(mut cfg) => {
                // SA mode: the analyser owns the tuning
                if self.demod_params.mode == Mode::Sa && self.sa.is_some() {
                    cfg.frequency = self.cfg.frequency;
                }
                // CATV mode: the controller owns the tuning while it works, and when idle the radio
                // stays where the last task left it, unless the UI asks for another frequency (it
                // does on entering the mode, sometimes after the controller was made)
                let asked = std::mem::replace(&mut self.asked_frequency, cfg.frequency);
                if self.demod_params.mode == Mode::Catv {
                    if let Some(c) = &self.catv {
                        if !c.is_idle() || cfg.frequency == asked {
                            cfg.frequency = self.cfg.frequency;
                        }
                    }
                }
                self.apply(cfg);
            }
            Cmd::Demod(p) => {
                // a mode change rebuilds the whole chain; a width change only the filters
                let mode_changed = p.mode != self.demod_params.mode;
                if mode_changed {
                    self.demod = Demod::new(p.mode, p.width);
                    self.channelizer = None;
                    self.rds = None;
                    self.audio.clear();
                    if self.demod_params.mode == Mode::Dab {
                        self.dab.release();
                        self.status.lock().dab = None;
                    }
                    // what these received is gone when their mode is left
                    self.adsb = None;
                    self.ais = None;
                    self.pager = None;
                    self.ism = None;
                    self.zigbee = None;
                    self.slow = None;
                    self.balloon = None;
                    let mut st = self.status.lock();
                    st.adsb = None;
                    st.ais = None;
                    st.pager = None;
                    st.ism = None;
                    st.zigbee = None;
                    st.slow = None;
                    st.balloon = None;
                    st.rds = None;
                    st.fm = FmStats::default();
                } else if p.width != self.demod_params.width {
                    self.demod.set_width(p.width);
                }
                if let Demod::Wfm(w) = &mut self.demod {
                    w.mpx.stereo_enabled = p.stereo;
                    w.mpx.set_deemphasis(p.deemphasis_us as f64);
                }
                if !p.rds {
                    self.rds = None;
                    self.status.lock().rds = None;
                }
                // a new station: forget the old RDS data
                if p.mode == Mode::Wfm
                    && p.channel_freq.abs_diff(self.demod_params.channel_freq) >= 50_000
                {
                    self.rds = None;
                    self.bler_history.clear();
                    self.status.lock().rds = None;
                }
                self.demod_params = p;
            }
            Cmd::Display {
                fft_size,
                averaging,
                frame_rate,
            } => {
                if fft_size != self.spectrum.size {
                    self.spectrum = SpectrumProcessor::new(fft_size, averaging);
                } else {
                    self.spectrum.averaging = averaging.max(1);
                }
                self.frame_rate = frame_rate.clamp(1, 120);
            }
            Cmd::Squelch { enabled, db } => self.squelch = (enabled, db),
            Cmd::StartRecording {
                path,
                only_squelch,
                stop_bytes,
                stop_secs,
            } => {
                self.finish_recording();
                match std::fs::File::create(&path) {
                    Ok(f) => {
                        let format = self.source.as_ref().map(|s| s.raw_format());
                        self.recorder = Some(Recorder {
                            file: std::io::BufWriter::with_capacity(4 << 20, f),
                            info: RecordingInfo {
                                path,
                                bytes: 0,
                                seconds: 0.0,
                                format,
                            },
                            only_squelch,
                            stop_bytes,
                            stop_secs,
                            rate: self.cfg.sample_rate,
                        });
                    }
                    Err(e) => {
                        self.status.lock().error = Some(format!("Could not create {path}: {e}"))
                    }
                }
            }
            Cmd::StopRecording => self.finish_recording(),
            Cmd::DabSelect(sid) => self.dab.select(sid),
            Cmd::DabRemembered(m) => self.dab.remembered = m,
            Cmd::MpxView(on) => self.mpx_view = on,
            Cmd::Lab(p) => {
                if let Some(l) = self.lab.as_mut() {
                    l.set_params(p.clone());
                }
                self.lab_params = Some(p);
            }
            Cmd::LabReset => {
                if let Some(l) = self.lab.as_mut() {
                    l.reset_stats();
                }
            }
            Cmd::Wireless(p) => {
                let restart_scan = self
                    .wl_params
                    .as_ref()
                    .map(|o| (o.mode, o.scanning(), o.wifi_channel, o.ble_channel))
                    != Some((p.mode, p.scanning(), p.wifi_channel, p.ble_channel));
                if restart_scan {
                    self.wl_step = 0;
                    self.wl_since = Instant::now();
                }
                if let Some(w) = &self.wireless {
                    w.params(p.clone());
                }
                self.wl_params = Some(p);
            }
            Cmd::WirelessReset => {
                if let Some(w) = &self.wireless {
                    w.reset();
                }
            }
            Cmd::Catv(a) => {
                let status = self.status.clone();
                let audio = self.audio.clone();
                self.catv
                    .get_or_insert_with(|| crate::catv::Controller::new(status, audio))
                    .action(a);
                (self.repaint)();
            }
            Cmd::AdsbHome(h) => {
                self.adsb_home = h;
                if let Some(a) = &mut self.adsb {
                    a.set_home(h);
                }
                if let Some(b) = &mut self.balloon {
                    b.set_home(h);
                }
            }
            Cmd::DecoderReset => {
                self.adsb = None;
                self.ais = None;
                self.pager = None;
                self.ism = None;
                self.zigbee = None;
                self.slow = None;
                self.balloon = None;
                let mut st = self.status.lock();
                st.adsb = None;
                st.ais = None;
                st.pager = None;
                st.ism = None;
                st.zigbee = None;
                st.slow = None;
                st.balloon = None;
            }
            Cmd::Zigbee(channel, dwell) => {
                if channel != self.zb_channel.0 {
                    self.zb_step = 0;
                    self.zb_since = Instant::now();
                }
                self.zb_channel = (channel, dwell);
            }
            Cmd::Slow(c) => {
                if let Some(s) = &mut self.slow {
                    s.set(&c);
                }
                self.slow_cfg = c;
            }
            Cmd::Analyzer(p) => {
                if let Some(a) = self.sa.as_mut() {
                    a.set_params(p.clone(), self.frame_rate);
                }
                self.sa_params = Some(p);
            }
        }
    }

    fn finish_recording(&mut self) {
        if let Some(mut r) = self.recorder.take() {
            if let Err(e) = r.file.flush() {
                return self.recording_failed(r, e);
            }
            let mut st = self.status.lock();
            st.recording = None;
            if r.info.bytes == 0 {
                // the mode takes no part in recording just now, or the squelch never opened
                st.recording_error = Some(format!("Nothing was recorded. The file is empty: {}", r.info.path));
            } else {
                st.recording_finished = Some(r.info);
            }
        }
    }

    /// The disk is full or gone: what was recorded so far stays, and the user is told.
    fn recording_failed(&mut self, r: Recorder, e: std::io::Error) {
        let text = format!("The recording broke off: {e}. The file is not complete: {}", r.info.path);
        crate::log_line(&text);
        let mut st = self.status.lock();
        st.recording = None;
        st.recording_error = Some(text);
    }

    /// Passes changed settings to the radio. After a refusal (false) the old frequency stays in
    /// `cfg`, so a mode that tunes by itself asks again with its next block.
    fn apply(&mut self, cfg: SourceConfig) -> bool {
        let done = self.source.as_mut().map_or(Ok(()), |s| s.apply(&cfg));
        let frequency = if done.is_ok() { cfg.frequency } else { self.cfg.frequency };
        self.cfg = SourceConfig { frequency, ..cfg };
        match done {
            Ok(()) => true,
            Err(e) => {
                self.status.lock().error = Some(e);
                false
            }
        }
    }

    fn stop_source(&mut self) {
        self.finish_recording();
        if let Some(mut s) = self.source.take() {
            s.stop();
        }
        self.iq_rx = None;
        self.dab.release();
        self.rds = None;
        let mut st = self.status.lock();
        st.running = false;
        st.playback = None;
        st.frames.clear();
        st.dab = None;
        st.rds = None;
        st.fm = FmStats::default();
    }

    /// Hands a block's raw bytes to the ring from which the Microscope takes them.
    fn keep(&mut self, blk: &mut IqBlock, center: f64) {
        let Some(format) = self.source.as_ref().map(|s| s.raw_format()) else { return };
        let mut ring = self.ring.lock();
        if blk.jumped {
            ring.clear();
        }
        ring.push(std::mem::take(&mut blk.raw), Tuning { format, center, rate: blk.rate });
    }

    /// Processes one block of IQ: spectrum, recording, demodulation, statistics.
    fn process(&mut self, mut blk: IqBlock) {
        let t0 = Instant::now();
        let rate = blk.rate as f64;
        let n = blk.samples.len();
        // displayed centre = hardware frequency + user offset (e.g. an upconverter)
        let center = blk.frequency as f64 + self.cfg.freq_offset as f64;

        // ---- SA mode: the analyser makes its own spectra and drives the tuning
        if self.demod_params.mode == Mode::Sa {
            // it hops all over the span: no use in a recording, so one that runs ends here
            self.finish_recording();
            if let Some(sp) = self.sa_params.clone() {
                self.process_sa(&blk, center, rate, sp);
            }
            self.load_acc += t0.elapsed().as_secs_f64();
            self.time_acc += n as f64 / rate;
            if self.last_stat.elapsed() >= Duration::from_millis(500) {
                let load = (self.load_acc / self.time_acc.max(1e-6)) as f32;
                self.load_acc = 0.0;
                self.time_acc = 0.0;
                self.publish_fm_stats(load);
                self.last_stat = Instant::now();
            }
            return;
        } else if self.sa.is_some() {
            self.sa = None;
            let mut st = self.status.lock();
            st.sa_info = None;
            st.sa_time = None;
        }

        // ---- CATV mode: the controller sweeps / captures and may own the tuning
        if self.demod_params.mode == Mode::Catv {
            if self.process_catv(&mut blk) {
                self.keep(&mut blk, center);
                self.load_acc += t0.elapsed().as_secs_f64();
                self.time_acc += n as f64 / rate;
                return;
            }
        } else if self.catv.is_some() {
            // leaving CATV: stop the controller (its analysis thread ends with it)
            self.catv = None;
        }

        // ---- spectrum
        // keep the newest fft_n samples in fft_tail: replace it outright if this block alone
        // is big enough, otherwise append and trim the oldest from the front
        let fft_n = self.spectrum.size;
        if n >= fft_n {
            self.fft_tail.clear();
            self.fft_tail.extend_from_slice(&blk.samples[n - fft_n..]);
        } else {
            self.fft_tail.extend_from_slice(&blk.samples);
            if self.fft_tail.len() > fft_n {
                let d = self.fft_tail.len() - fft_n;
                self.fft_tail.drain(..d);
            }
        }
        self.since_frame += n;
        let frame_every = (rate / self.frame_rate as f64) as usize;
        if self.since_frame >= frame_every && self.fft_tail.len() >= fft_n {
            self.since_frame = 0;
            let db = self.spectrum.compute(&self.fft_tail).to_vec();
            self.channel_db = self.measure_channel(&db, center, rate);
            let input_db = {
                // mean |IQ|² over every 4th sample of the tail (cheap estimate), in dB
                let p: f32 = self
                    .fft_tail
                    .iter()
                    .step_by(4)
                    .map(|c| c.norm_sqr())
                    .sum::<f32>()
                    / (fft_n / 4) as f32;
                10.0 * p.max(1e-20).log10()
            };
            let mut st = self.status.lock();
            // CATV with nothing to do: keep the last sweep on the display. The radio only hears
            // 20 MHz of it, wherever it was left. No waterfall row: nothing new was measured.
            // (The input level below still comes from the live samples.)
            let idle = self.catv.as_ref().is_some_and(|c| c.is_idle()) && st.fixed_tuning.is_none();
            let sweep = if idle { st.catv.as_ref().and_then(|c| c.sweep_frame()) } else { None };
            let frame = match sweep {
                Some((db, center, rate)) => SpectrumFrame {
                    db,
                    center: center + self.cfg.freq_offset as f64,
                    rate,
                    complete: false,
                },
                None => SpectrumFrame {
                    db,
                    center,
                    rate,
                    complete: true,
                },
            };
            if st.frames.len() >= 16 {
                st.frames.pop_front();
            }
            st.frames.push_back(frame);
            st.channel_db = self.channel_db;
            st.squelch_open = self.squelch_open;
            st.sample_rate = blk.rate;
            st.hw_frequency = blk.frequency;
            st.input_level_db = input_db;
            drop(st);
            (self.repaint)();
        }
        self.squelch_open = !self.squelch.0 || self.channel_db >= self.squelch.1;

        // ---- recording
        let mut written = Ok(());
        if let Some(r) = self.recorder.as_mut() {
            if !r.only_squelch || self.squelch_open {
                written = r.file.write_all(&blk.raw);
                r.info.bytes += blk.raw.len() as u64;
                // bytes per complex sample for this format (e.g. 2 for cu8), → seconds
                let bps = r.info.format.map(|f| f.bytes_per_sample()).unwrap_or(2) as f64;
                r.info.seconds = r.info.bytes as f64 / bps / r.rate.max(1) as f64;
            }
            let done = (r.stop_bytes > 0 && r.info.bytes >= r.stop_bytes)
                || (r.stop_secs > 0 && r.info.seconds >= r.stop_secs as f64);
            let info = r.info.clone();
            self.status.lock().recording = Some(info);
            if let Err(e) = written {
                if let Some(r) = self.recorder.take() {
                    self.recording_failed(r, e);
                }
            } else if done {
                self.finish_recording();
            }
        }

        // ---- what the Microscope can freeze: the raw bytes, which nothing here needs any more
        self.keep(&mut blk, center);

        // ---- demodulation
        // clone the small params struct so `self` can be borrowed mutably below
        let p = self.demod_params.clone();
        self.audio_buf.clear();
        if !matches!(p.mode, Mode::Wifi | Mode::Bt) && self.wireless.is_some() {
            self.wireless = None;
            self.status.lock().wireless = Default::default();
        }
        match p.mode {
            Mode::Off | Mode::Catv => {}
            Mode::Wifi | Mode::Bt => {
                if let Some(wp) = self.wl_params.clone().filter(|w| Some(w.mode) == p.mode.wireless()) {
                    // channel scan: the engine owns the source, so it retunes
                    let due = wp.scanning() && self.wl_since.elapsed() >= wp.dwell();
                    if due && !crate::wireless::scan_held(&self.status.lock().wireless) {
                        self.wl_step += 1;
                        self.wl_since = Instant::now();
                    }
                    let want = wp.tune_freq(wp.channel_at(self.wl_step));
                    if self.cfg.frequency != want
                        && self
                            .source
                            .as_ref()
                            .is_some_and(|s| s.fixed_tuning().is_none())
                    {
                        let mut cfg = self.cfg.clone();
                        cfg.frequency = want;
                        self.apply(cfg);
                    }
                    let status = &self.status;
                    let w = self.wireless.get_or_insert_with(|| {
                        let tables = crate::wireless::Shared::default();
                        status.lock().wireless = tables.clone();
                        crate::wireless::Worker::spawn(tables, wp.clone())
                    });
                    if blk.jumped {
                        w.jump();
                    }
                    w.block(std::mem::take(&mut blk.samples), center as u64, blk.rate);
                }
            }
            Mode::Adsb => {
                // the messages are found by their power alone, so 1090 MHz only has to be somewhere
                // in the band, not in its middle
                if (crate::adsb::FREQ as f64 - center).abs() + 0.8e6 > rate / 2.0 {
                    self.status.lock().adsb = Some(Default::default());
                } else {
                    let home = self.adsb_home;
                    let rx = match &mut self.adsb {
                        Some(a) if a.rate() == blk.rate => a,
                        a => {
                            let a = a.insert(crate::adsb::Receiver::new(blk.rate));
                            a.set_home(home);
                            a
                        }
                    };
                    if let Some(s) = rx.process(&blk.samples) {
                        self.status.lock().adsb = Some(s);
                        (self.repaint)();
                    }
                }
            }
            Mode::Ais => {
                // both channels have to be in the band, anywhere
                if !crate::ais::Receiver::in_band(rate, center) {
                    self.ais = None;
                    self.status.lock().ais = Some(Default::default());
                } else {
                    let rx = match &mut self.ais {
                        Some(a) if a.fits(blk.rate, center) => a,
                        a => a.insert(crate::ais::Receiver::new(blk.rate, center)),
                    };
                    if let Some(s) = rx.process(&blk.samples) {
                        self.status.lock().ais = Some(s);
                        (self.repaint)();
                    }
                }
            }
            Mode::Ism => {
                // the decoders watch 1 MHz to either side of the middle, whatever the band is
                if (p.channel_freq as f64 - center).abs() < rate / 2.0 {
                    let rx = match &mut self.ism {
                        Some(r) if r.fits(blk.rate, center) => r,
                        r => {
                            self.status.lock().ism = None;
                            r.insert(crate::ism::Receiver::new(blk.rate, center))
                        }
                    };
                    if let Some(s) = rx.process(&blk.samples) {
                        self.status.lock().ism = Some(s);
                        (self.repaint)();
                    }
                }
            }
            Mode::Zigbee => {
                let (channel, dwell) = self.zb_channel;
                if channel == crate::zigbee::ALL && self.zb_since.elapsed() >= dwell {
                    self.zb_step += 1;
                    self.zb_since = Instant::now();
                }
                let fixed = self.source.as_ref().is_some_and(|s| s.fixed_tuning().is_some());
                let want = crate::zigbee::tune(channel, self.zb_step);
                if self.cfg.frequency != want && !fixed {
                    let mut cfg = self.cfg.clone();
                    cfg.frequency = want;
                    self.apply(cfg);
                }
                let rx = self.zigbee.get_or_insert_with(crate::zigbee::Receiver::new);
                if let Some(s) = rx.process(std::mem::take(&mut blk.samples), blk.rate, center, blk.jumped, fixed) {
                    self.status.lock().zigbee = Some(s);
                    (self.repaint)();
                }
            }
            Mode::Balloon => {
                // another place in a recording: the balloons would jump
                if blk.jumped {
                    self.balloon = None;
                }
                let home = self.adsb_home;
                let rx = self.balloon.get_or_insert_with(|| {
                    let mut r = crate::sonde::Receiver::new(blk.rate, center);
                    r.set_home(home);
                    r
                });
                // another part of the band: the balloons stay in the list
                rx.tune(blk.rate, center);
                if let Some(s) = rx.process(&blk.samples) {
                    self.status.lock().balloon = Some(s);
                    (self.repaint)();
                }
            }
            Mode::Slow => {
                // another place in a recording: the phase doesn't go on
                if blk.jumped {
                    self.slow = None;
                    self.balloon = None;
                }
                let cfg = &self.slow_cfg;
                if (cfg.freq as f64 - center).abs() + crate::slow::HALF_BAND < rate / 2.0 {
                    let rx = self.slow.get_or_insert_with(|| crate::slow::Receiver::new(blk.rate, cfg.clone()));
                    if let Some(s) = rx.process(&blk.samples, blk.rate, center) {
                        self.status.lock().slow = Some(s);
                        (self.repaint)();
                    }
                }
            }
            Mode::Pager => {
                let out_rate = crate::pager::fsk::RATE;
                let key = (blk.rate, Mode::Pager);
                if self.channelizer.is_none() || self.chan_key != key {
                    self.channelizer = Some(Channelizer::new(rate, out_rate, 10_000.0));
                    self.chan_key = key;
                }
                let offset = p.channel_freq as f64 - center;
                let ch = self.channelizer.as_mut().unwrap();
                ch.set_offset(offset);
                self.bb.clear();
                ch.process(&blk.samples, &mut self.bb);
                if offset.abs() < rate / 2.0 {
                    let rx = self.pager.get_or_insert_with(crate::pager::Receiver::new);
                    if let Some(s) = rx.process(&self.bb) {
                        self.status.lock().pager = Some(s);
                        (self.repaint)();
                    }
                }
            }
            Mode::Dab => {
                // a DAB ensemble is 1.536 MHz wide: all of it (±768 kHz) must be in the band
                let offset = p.channel_freq as f64 - center;
                let ch_ok = offset.abs() + 768_000.0 <= rate / 2.0;
                if !ch_ok {
                    // channel outside the received band
                } else if blk.rate == DAB_RATE && offset.abs() < 1.0 {
                    // normal case: source already at 2.048 Msps and centred, feed it directly
                    self.dab
                        .process(&blk.samples, blk.rate, p.channel_freq, &mut self.audio_buf);
                } else {
                    let key = (blk.rate, Mode::Dab);
                    if self.channelizer.is_none() || self.chan_key != key {
                        self.channelizer = Some(Channelizer::new(rate, DAB_RATE as f64, 780_000.0));
                        self.chan_key = key;
                    }
                    let ch = self.channelizer.as_mut().unwrap();
                    ch.set_offset(offset);
                    self.bb.clear();
                    ch.process(&blk.samples, &mut self.bb);
                    // take bb out of self so we can pass &bb and &mut self.audio_buf together
                    // (two borrows of different parts of self through a method call)
                    let bb = std::mem::take(&mut self.bb);
                    self.dab
                        .process(&bb, DAB_RATE, p.channel_freq, &mut self.audio_buf);
                    self.bb = bb;
                }
                if !self.audio_buf.is_empty() {
                    self.audio.push(&self.audio_buf);
                }
                // DabState can be large (slideshow image), so only clone it when it changed
                let serial = self.dab.state_serial;
                if serial != self.dab_published {
                    let mut st = self.status.lock();
                    st.dab = Some(self.dab.state.clone());
                    st.dab_remembered = self.dab.remembered.clone();
                    st.dab_error = self.dab.error.clone();
                    drop(st);
                    self.dab_published = serial;
                }
            }
            mode => {
                let out_rate = mode.baseband_rate();
                let key = (blk.rate, mode);
                if self.channelizer.is_none() || self.chan_key != key {
                    // WFM keeps ±96 kHz (MPX up to 60 kHz + Carson bandwidth); others 45 % of rate
                    let pass = match mode {
                        Mode::Wfm => 96_000.0,
                        _ => out_rate as f64 * 0.45,
                    };
                    self.channelizer = Some(Channelizer::new(rate, out_rate as f64, pass));
                    self.chan_key = key;
                }
                let offset = p.channel_freq as f64 - center;
                let ch = self.channelizer.as_mut().unwrap();
                ch.set_offset(offset);
                self.bb.clear();
                ch.process(&blk.samples, &mut self.bb);
                let in_band = offset.abs() < rate / 2.0;
                self.demod.process(&self.bb, &mut self.audio_buf);
                // LAB: test-signal analysis on the same baseband
                if mode == Mode::Lab {
                    if let Some(lp) = &self.lab_params {
                        let lab = self
                            .lab
                            .get_or_insert_with(|| LabAnalyzer::new(out_rate as f64, lp.clone()));
                        if in_band {
                            lab.process(&self.bb);
                        }
                        if self.lab_published.elapsed() >= Duration::from_millis(100) {
                            self.lab_published = Instant::now();
                            let snap = lab.status(1200);
                            self.status.lock().lab = Some(snap);
                        }
                    }
                } else if self.lab.is_some() {
                    self.lab = None;
                    self.status.lock().lab = None;
                }
                // WFM: hand the MPX produced by this block to RDS and the MPX view
                if let Demod::Wfm(w) = &mut self.demod {
                    let mpx = &w.mpx.mpx;
                    if p.rds {
                        // create the decoder on first use (it is set to None to reset it)
                        let rds = self.rds.get_or_insert_with(|| {
                            RdsDecoder::new(crate::dsp::mpx::MPX_RATE as f64)
                        });
                        rds.process(mpx);
                    }
                    if self.mpx_view {
                        self.mpx_tail.extend(mpx.iter().map(|&x| C32::new(x, 0.0)));
                        let n = self.mpx_spec.size * 2;
                        if self.mpx_tail.len() > n {
                            let d = self.mpx_tail.len() - n;
                            self.mpx_tail.drain(..d);
                        }
                    }
                }
                // squelched or tuned outside the received band: keep timing, send silence
                if !self.squelch_open || !in_band {
                    for s in self.audio_buf.iter_mut() {
                        *s = [0.0, 0.0];
                    }
                }
                self.audio.push(&self.audio_buf);
            }
        }

        // ---- load
        self.load_acc += t0.elapsed().as_secs_f64();
        self.time_acc += n as f64 / rate;
        if self.last_stat.elapsed() >= Duration::from_millis(500) {
            let load = (self.load_acc / self.time_acc.max(1e-6)) as f32;
            self.load_acc = 0.0;
            self.time_acc = 0.0;
            self.publish_fm_stats(load);
            self.last_stat = Instant::now();
        }
    }

    /// Every 0.5 s: copy FM, RDS and load figures into `Status`. All values are gathered into
    /// locals first, then the lock is taken once for the writes.
    fn publish_fm_stats(&mut self, load: f32) {
        let mut fm = FmStats::default();
        let mut mpx_spec = Vec::new();
        if let Demod::Wfm(w) = &mut self.demod {
            fm.active = true;
            fm.pilot_db = w.mpx.pilot_level_db();
            fm.pilot_locked = w.mpx.pilot_locked;
            fm.stereo = w.mpx.is_stereo();
            fm.deviation_khz = w.mpx.take_peak_deviation_hz() / 1000.0;
            fm.pll_hz = w.mpx.pll_freq_hz();
            if self.mpx_view && self.mpx_tail.len() >= self.mpx_spec.size {
                let tail = self.mpx_tail.clone();
                let db = self.mpx_spec.compute(&tail);
                // real signal: keep the positive half (0..96 kHz)
                let n = db.len();
                mpx_spec = db[n / 2..].to_vec();
            }
        }
        let mut rds_station = None;
        let mut rs = RdsStats::default();
        if let Some(r) = self.rds.as_mut() {
            fm.rds_level = r.demod.carrier_level;
            fm.costas_lock = r.demod.costas_lock;
            let groups = r.sync.groups_total;
            // groups since the last tick / 0.5 s
            let gps = (groups - self.rds_last_groups) as f32 / 0.5;
            self.rds_last_groups = groups;
            let bler = r.sync.bler_recent();
            self.bler_history
                .push(if r.sync.synced { bler } else { 1.0 });
            if self.bler_history.len() > 120 {
                self.bler_history.remove(0);
            }
            rs = RdsStats {
                synced: r.sync.synced,
                bler,
                bler_history: self.bler_history.clone(),
                groups_per_sec: gps,
                groups_total: groups,
                blocks_ok: r.sync.blocks_ok,
                blocks_corrected: r.sync.blocks_corrected,
                blocks_failed: r.sync.blocks_failed,
                symbols: r.demod.symbols.iter().copied().collect(),
            };
            if r.parser.st.pi.is_some() {
                rds_station = Some(r.parser.st.clone());
            }
        } else {
            self.rds_last_groups = 0;
        }
        let mut st = self.status.lock();
        st.load = load;
        st.fm = fm;
        if !mpx_spec.is_empty() {
            st.mpx_spectrum = mpx_spec;
        }
        st.rds = rds_station;
        st.rds_stats = rs;
        drop(st);
        (self.repaint)();
    }

    /// CATV mode: hand the block to the controller, retune if it asks to, publish its sweep
    /// frames. Returns true when the block was used up (sweep / probe: no normal spectrum).
    fn process_catv(&mut self, blk: &mut IqBlock) -> bool {
        let status = self.status.clone();
        let audio = self.audio.clone();
        let ctl = self
            .catv
            .get_or_insert_with(|| crate::catv::Controller::new(status, audio));
        // the engine dropped queued blocks since the last one: a lock capture isn't contiguous
        let ov = self.status.lock().overflow_blocks;
        if ov != self.catv_overflows {
            ctl.gap = true;
            self.catv_overflows = ov;
        }
        let out = ctl.process(&mut blk.samples, blk.frequency, blk.rate);
        if let Some(f) = out.tune.or(self.catv_retry.take()) {
            if self
                .source
                .as_ref()
                .is_some_and(|s| s.fixed_tuning().is_none())
            {
                let mut cfg = self.cfg.clone();
                // the controller works in hardware frequencies; settings hold displayed ones
                cfg.frequency = (f as i64 + cfg.freq_offset).max(0) as u64;
                if !self.apply(cfg) {
                    self.catv_retry = Some(f);
                }
            }
        }
        if !out.frames.is_empty() || out.consumed {
            let mut st = self.status.lock();
            for (db, center, span, complete) in out.frames {
                if st.frames.len() >= 16 {
                    st.frames.pop_front();
                }
                st.frames.push_back(SpectrumFrame {
                    db,
                    center: center + self.cfg.freq_offset as f64,
                    rate: span,
                    complete,
                });
            }
            st.sample_rate = blk.rate;
            st.hw_frequency = blk.frequency;
            drop(st);
            (self.repaint)();
        }
        out.consumed
    }

    /// SA mode: run the analyser on a block, publish its output and retune if it asks to.
    fn process_sa(&mut self, blk: &IqBlock, center: f64, rate: f64, sp: crate::sa::SaParams) {
        let fr = self.frame_rate;
        let a = self
            .sa
            .get_or_insert_with(|| crate::sa::Analyzer::new(sp.clone(), rate, fr));
        a.set_params(sp, fr);
        if self
            .source
            .as_ref()
            .is_some_and(|s| s.fixed_tuning().is_some())
        {
            // IQ file: it can't retune, so analyse whatever band it has
            a.tune = center.round();
        }
        a.process(&blk.samples, center, rate);
        let frames = std::mem::take(&mut a.frames);
        let trace = a.time_trace.take();
        let info = a.info.clone();
        let want = a.tune.max(0.0).round() as u64;
        if self.cfg.frequency != want
            && self
                .source
                .as_ref()
                .is_some_and(|s| s.fixed_tuning().is_none())
        {
            let mut cfg = self.cfg.clone();
            cfg.frequency = want;
            if !self.apply(cfg) {
                if let Some(a) = self.sa.as_mut() {
                    a.refused();
                }
            }
        }
        let input_db = {
            let p: f32 = blk
                .samples
                .iter()
                .step_by(8)
                .map(|c| c.norm_sqr())
                .sum::<f32>()
                / (blk.samples.len() / 8).max(1) as f32;
            10.0 * p.max(1e-20).log10()
        };
        let mut st = self.status.lock();
        let had = !frames.is_empty() || trace.is_some();
        for f in frames {
            if st.frames.len() >= 16 {
                st.frames.pop_front();
            }
            st.frames.push_back(SpectrumFrame {
                db: f.db,
                center: f.center,
                rate: f.rate,
                complete: f.complete,
            });
        }
        if trace.is_some() {
            st.sa_time = trace;
        }
        st.sa_info = Some(info);
        st.sample_rate = blk.rate;
        st.hw_frequency = blk.frequency;
        st.input_level_db = input_db;
        drop(st);
        if had {
            (self.repaint)();
        }
    }

    /// Mean power over the channel's passband, from the spectrum (dBFS per bin).
    fn measure_channel(&self, db: &[f32], center: f64, rate: f64) -> f32 {
        let p = &self.demod_params;
        if p.mode == Mode::Off {
            return -150.0;
        }
        // passband edges relative to the spectrum centre, in Hz
        let (lo, hi) = p.mode.passband(p.width);
        let n = db.len() as f64;
        let f_lo = p.channel_freq as f64 + lo - center;
        let f_hi = p.channel_freq as f64 + hi - center;
        // Hz offset → bin index in the FFT-shifted spectrum: −rate/2 is bin 0, centre is n/2
        let bin = |f: f64| (((f / rate) + 0.5) * n).round().clamp(0.0, n - 1.0) as usize;
        let (a, b) = (bin(f_lo), bin(f_hi.max(f_lo + rate / n)));
        if b <= a {
            return db[a];
        }
        // dB → linear power for each bin in a..=b, then average (adding dB values is wrong)
        let mean_p: f64 = db[a..=b.min(db.len() - 1)]
            .iter()
            .map(|&d| 10f64.powf(d as f64 / 10.0))
            .sum::<f64>()
            / (b - a + 1) as f64;
        // total channel power: sum over the bins
        (10.0 * (mean_p * (b - a + 1) as f64).max(1e-20).log10()) as f32
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catv::{Action, RATE};

    /// A radio that only remembers where it was tuned.
    struct FakeRadio(Arc<Mutex<u64>>);
    impl Source for FakeRadio {
        fn start(&mut self, _: Sender<IqBlock>) -> Result<(), String> {
            Ok(())
        }
        fn stop(&mut self) {}
        fn apply(&mut self, cfg: &SourceConfig) -> Result<(), String> {
            *self.0.lock() = source::hw_freq(cfg);
            Ok(())
        }
        fn raw_format(&self) -> FileFormat {
            FileFormat::Cs8
        }
        fn description(&self) -> String {
            "fake".into()
        }
    }

    struct Rig {
        w: Worker,
        tuned: Arc<Mutex<u64>>,
    }
    impl Rig {
        /// A HackRF in CATV mode, tuned to `freq`.
        fn new(freq: u64) -> Rig {
            let tuned = Arc::new(Mutex::new(freq));
            let (_, rx) = bounded(1);
            let mut w = Worker::new(rx, Default::default(), AudioShared::new(), Box::new(|| {}));
            w.source = Some(Box::new(FakeRadio(tuned.clone())));
            w.cfg = Self::cfg(freq);
            w.asked_frequency = freq;
            w.demod_params.mode = Mode::Catv;
            Rig { w, tuned }
        }
        fn cfg(frequency: u64) -> SourceConfig {
            SourceConfig { frequency, sample_rate: RATE, ..Default::default() }
        }
        /// Feeds blocks from wherever the radio is tuned; returns the last frame's
        /// (low edge, high edge) in MHz.
        fn run(&mut self, blocks: usize) -> Option<(f64, f64)> {
            let mut last = None;
            for _ in 0..blocks {
                let samples = (0..131_072).map(|i| C32::new(0.01, (i % 7) as f32 * 0.001)).collect();
                let frequency = *self.tuned.lock();
                self.w.process(IqBlock { samples, raw: Vec::new(), frequency, rate: RATE, jumped: false, lost: false });
                if let Some(f) = self.w.status.lock().frames.drain(..).last() {
                    last = Some(((f.center - f.rate / 2.0) / 1e6, (f.center + f.rate / 2.0) / 1e6));
                }
            }
            last
        }
        fn sweep(&mut self, a: u64, b: u64) {
            self.w.handle(Cmd::Catv(Action::Sweep { start: a * 1_000_000, stop: b * 1_000_000, continuous: false }));
            for _ in 0..5000 {
                self.run(1);
                if self.w.catv.as_ref().unwrap().is_idle() {
                    return;
                }
            }
            panic!("the sweep never ended");
        }
    }

    /// The main display keeps the sweep instead of the 20 MHz the radio was left at, also after
    /// a visit to another mode; a lock shows the live channel.
    #[test]
    fn catv_display_holds_the_sweep() {
        let mut r = Rig::new(100_000_000);
        r.sweep(100, 300);
        assert_eq!(r.run(20), Some((100.0, 300.0)));
        r.w.handle(Cmd::Catv(Action::Lock(200_000_000)));
        assert_eq!(r.run(20), Some((190.0, 210.0)));
        r.w.handle(Cmd::Catv(Action::Stop));
        assert_eq!(r.run(20), Some((100.0, 300.0)));
        // another mode and back
        r.w.demod_params.mode = Mode::Off;
        *r.tuned.lock() = 2_437_000_000;
        assert_eq!(r.run(20), Some((2427.0, 2447.0)));
        r.w.demod_params.mode = Mode::Catv;
        assert_eq!(r.run(20), Some((100.0, 300.0)));
        r.sweep(1, 201);
        assert_eq!(r.run(20), Some((1.0, 201.0)));
        r.w.handle(Cmd::Catv(Action::Clear));
        assert_eq!(r.run(20), Some((-4.0, 16.0)));
    }

    /// Coming from WIFI, the frequency can arrive after the first CATV block: it still counts.
    /// A gain change afterwards doesn't move the radio.
    #[test]
    fn catv_takes_the_frequency_on_entry() {
        let mut r = Rig::new(2_437_000_000);
        r.run(1);
        r.w.handle(Cmd::Source(Rig::cfg(370_000_000)));
        assert_eq!(r.run(20), Some((360.0, 380.0)));
        r.sweep(100, 200);
        let parked = *r.tuned.lock();
        r.w.handle(Cmd::Source(SourceConfig { hackrf_vga: 10, ..Rig::cfg(370_000_000) }));
        assert_eq!(*r.tuned.lock(), parked);
    }
}

#[cfg(test)]
mod failure_tests {
    use super::*;
    use crate::settings::SourceKind;

    fn worker() -> (Worker, Arc<Mutex<Status>>) {
        let status = Arc::new(Mutex::new(Status::default()));
        let (_, rx) = bounded(1);
        (Worker::new(rx, status.clone(), AudioShared::new(), Box::new(|| {})), status)
    }

    /// A file of silence as the source.
    fn silence(name: &str, bytes: usize) -> SourceConfig {
        let path = std::env::temp_dir().join(format!("etherlark-{}-{name}.cu8", std::process::id()));
        std::fs::write(&path, vec![127u8; bytes]).unwrap();
        SourceConfig {
            kind: SourceKind::File,
            file_path: path.to_string_lossy().into_owned(),
            file_format: FileFormat::Cu8,
            file_rate: 2_000_000,
            file_repeat: true,
            ..Default::default()
        }
    }

    fn record(path: String) -> Cmd {
        Cmd::StartRecording { path, only_squelch: false, stop_bytes: 0, stop_secs: 0 }
    }

    /// /dev/full is a disk without room. The write buffer hides that for the first 4 MB, and a
    /// shorter recording finds out at its end.
    #[cfg(target_os = "linux")]
    #[test]
    fn a_full_disk_is_reported() {
        for blocks in [3, 60] {
            let (mut w, status) = worker();
            w.handle(record("/dev/full".into()));
            for _ in 0..blocks {
                w.process(IqBlock {
                    samples: vec![C32::new(0.0, 0.0); 50_000],
                    raw: vec![127; 100_000],
                    frequency: 0,
                    rate: 2_000_000,
                    jumped: false,
                    lost: false,
                });
            }
            assert_eq!(w.recorder.is_none(), blocks == 60, "it breaks off by itself when the buffer is full");
            w.handle(Cmd::StopRecording);
            let st = status.lock();
            assert!(st.recording_error.as_ref().is_some_and(|e| e.contains("not complete")));
            assert!(st.recording_finished.is_none() && st.recording.is_none());
        }
    }

    /// Closing the app keeps the last seconds of a recording.
    #[test]
    fn closing_waits_for_the_recording() {
        let out = std::env::temp_dir().join(format!("etherlark-{}-closing.cu8", std::process::id()));
        let e = Engine::spawn(AudioShared::new(), || {});
        e.send(Cmd::Start(silence("played", 1_000_000)));
        e.send(record(out.to_string_lossy().into_owned()));
        std::thread::sleep(Duration::from_millis(400));
        assert!(e.close(Duration::from_secs(5)));
        let st = e.status.lock();
        let told = st.recording_finished.as_ref().expect("finished").bytes;
        assert!(told > 0 && !st.running, "{told} {} {:?}", st.running, st.error);
        assert_eq!(std::fs::metadata(&out).unwrap().len(), told);
        let _ = std::fs::remove_file(out);
    }

    /// Runs `f` and fails when it takes longer than `limit`, instead of waiting with it for ever.
    fn within<T: Send + 'static>(what: &str, limit: u64, f: impl FnOnce() -> T + Send + 'static) -> T {
        let (tx, rx) = bounded(1);
        let t0 = Instant::now();
        std::thread::spawn(move || {
            let _ = tx.send(f());
        });
        let r = rx.recv_timeout(Duration::from_secs(limit)).unwrap_or_else(|e| panic!("{what}: {e}"));
        println!("{what}: {:.2} s", t0.elapsed().as_secs_f64());
        r
    }

    /// Needs the radio: retunes and stops while nobody takes the blocks, which froze versions up to
    /// 1.0.1, then a refused setting, a sweep, and a recording that the closing app must keep. It
    /// only receives, and the antenna doesn't matter.
    fn radio(kind: SourceKind, rate: u32, refused: Option<SourceConfig>) {
        // short USB blocks, as the app asks of the RTL-SDR
        let low_latency = kind == SourceKind::RtlSdr;
        let cfg = SourceConfig { kind, sample_rate: rate, frequency: 100_000_000, low_latency, ..Default::default() };
        let span = rate as f64 * 40.0;
        let c = cfg.clone();
        within("retune and stop with a full channel", 20, move || {
            let mut s = source::open(&c).expect("a radio that no other program uses");
            println!("{}, warning: {:?}", s.description(), s.warning());
            let (tx, rx) = bounded(4);
            s.start(tx).unwrap();
            std::thread::sleep(Duration::from_secs(1));
            assert!(rx.is_full(), "no samples");
            for k in 1..=10 {
                s.apply(&SourceConfig { frequency: 100_000_000 + k * 10_000_000, ..c.clone() }).unwrap();
            }
            while rx.try_recv().is_ok() {}
            let b = rx.recv_timeout(Duration::from_secs(2)).expect("samples after the retunes");
            assert!(b.lost || rx.recv_timeout(Duration::from_secs(2)).unwrap().lost, "the gap is not marked");
            std::thread::sleep(Duration::from_secs(1));
            s.stop();
        });

        let e = Engine::spawn(AudioShared::new(), || {});
        let wait = |what: &str, secs: u64, ok: &dyn Fn(&mut Status) -> bool| {
            let t0 = Instant::now();
            while !ok(&mut e.status.lock()) {
                assert!(t0.elapsed() < Duration::from_secs(secs), "{what}: {:?}", e.status.lock().error);
                std::thread::sleep(Duration::from_millis(20));
            }
            println!("{what}: {:.2} s", t0.elapsed().as_secs_f64());
        };
        e.send(Cmd::Start(cfg.clone()));
        wait("frames", 8, &|s| !s.frames.is_empty());
        if let Some(r) = refused {
            e.send(Cmd::Source(SourceConfig { kind, sample_rate: rate, frequency: cfg.frequency, ..r }));
            wait("refusal", 5, &|s| s.error.take().inspect(|e| println!("{e}")).is_some_and(|e| e.contains("did not accept")));
            e.send(Cmd::Source(cfg.clone()));
            e.status.lock().frames.clear();
            wait("frames again", 5, &|s| !s.frames.is_empty() && s.error.is_none());
        }
        let out = std::env::temp_dir().join(format!("etherlark-{}-radio.iq", std::process::id()));
        e.send(record(out.to_string_lossy().into_owned()));
        std::thread::sleep(Duration::from_secs(2));
        e.send(Cmd::StopRecording);
        wait("recording saved", 5, &|s| s.recording_finished.take().is_some_and(|r| r.seconds > 1.0));
        e.send(Cmd::Demod(DemodParams {
            mode: Mode::Sa,
            width: 10_000,
            channel_freq: 0,
            stereo: false,
            deemphasis_us: 50.0,
            rds: false,
        }));
        e.send(Cmd::Analyzer(crate::sa::SaParams {
            center: 500e6,
            span,
            rbw: 100e3,
            avg: 1,
            dc_notch: true,
            zs_time: 0.01,
            zs_trigger: None,
        }));
        let whole = move |s: &mut Status| s.frames.drain(..).any(|f| f.complete && f.rate > span * 0.9);
        wait("sweep", 60, &whole);
        wait("sweep", 60, &whole);
        e.send(Cmd::Demod(DemodParams {
            mode: Mode::Off,
            width: 10_000,
            channel_freq: 0,
            stereo: false,
            deemphasis_us: 50.0,
            rds: false,
        }));
        e.send(record(out.to_string_lossy().into_owned()));
        std::thread::sleep(Duration::from_secs(2));
        let t0 = Instant::now();
        assert!(e.close(Duration::from_secs(5)), "closing took too long");
        println!("closed: {:.2} s, {} overflows", t0.elapsed().as_secs_f64(), e.status.lock().overflow_blocks);
        let told = e.status.lock().recording_finished.take().expect("finished").bytes;
        assert!(told > 0 && std::fs::metadata(&out).unwrap().len() == told);
        let _ = std::fs::remove_file(out);
        // and everything is free again
        within("open again", 10, move || source::open(&cfg).map(|_| ()).unwrap());
    }

    ///     cargo test --release radio_ -- --ignored --nocapture --test-threads 1
    #[test]
    #[ignore]
    fn radio_hackrf() {
        // 48 dB is more than libhackrf takes. The frequency is no test: some firmware accepts any.
        radio(SourceKind::HackRf, 20_000_000, Some(SourceConfig { hackrf_lna: 48, ..Default::default() }));
    }

    #[test]
    #[ignore]
    fn radio_rtlsdr() {
        radio(SourceKind::RtlSdr, 2_400_000, None);
    }

    /// The analyzer doesn't record: a running recording ends when it takes over, and is told of. One
    /// that got nothing isn't called saved.
    #[test]
    fn the_analyzer_ends_a_recording() {
        let (mut w, status) = worker();
        let out = std::env::temp_dir().join(format!("etherlark-{}-analyzer.cu8", std::process::id()));
        let path = out.to_string_lossy().into_owned();
        let blk = || IqBlock {
            samples: vec![C32::new(0.0, 0.0); 5_000],
            raw: vec![127; 10_000],
            frequency: 0,
            rate: 2_000_000,
            jumped: false,
            lost: false,
        };
        w.handle(record(path.clone()));
        w.process(blk());
        w.demod_params.mode = Mode::Sa;
        w.process(blk());
        assert_eq!(status.lock().recording_finished.take().expect("finished").bytes, 10_000);
        assert!(status.lock().recording_error.is_none());
        w.handle(record(path));
        w.process(blk());
        assert!(status.lock().recording_error.take().is_some_and(|e| e.starts_with("Nothing was recorded")));
        assert!(status.lock().recording_finished.is_none());
        let _ = std::fs::remove_file(out);
    }

    /// A radio that refuses everything above 2 GHz.
    struct Picky(Arc<Mutex<u64>>);
    impl Source for Picky {
        fn start(&mut self, _: Sender<IqBlock>) -> Result<(), String> {
            Ok(())
        }
        fn stop(&mut self) {}
        fn apply(&mut self, cfg: &SourceConfig) -> Result<(), String> {
            if cfg.frequency > 2_000_000_000 {
                return Err("The radio did not accept".into());
            }
            *self.0.lock() = cfg.frequency;
            Ok(())
        }
        fn raw_format(&self) -> FileFormat {
            FileFormat::Cs8
        }
        fn description(&self) -> String {
            "picky".into()
        }
    }

    #[test]
    fn a_refused_frequency_is_reported_and_a_sweep_goes_on() {
        let (mut w, status) = worker();
        let tuned = Arc::new(Mutex::new(1_000_000_000));
        w.source = Some(Box::new(Picky(tuned.clone())));
        let at = |frequency| SourceConfig { frequency, sample_rate: 20_000_000, ..Default::default() };
        w.cfg = at(1_000_000_000);
        w.handle(Cmd::Source(at(3_000_000_000)));
        assert!(status.lock().error.take().is_some());
        assert_eq!(w.cfg.frequency, 1_000_000_000);
        w.handle(Cmd::Source(at(1_100_000_000)));
        assert!(status.lock().error.is_none());
        assert_eq!(w.cfg.frequency, 1_100_000_000);

        // half of this sweep is out of reach: that half stays empty, and the sweep still ends
        w.demod_params.mode = Mode::Sa;
        w.sa_params = Some(crate::sa::SaParams {
            center: 2e9,
            span: 200e6,
            rbw: 100e3,
            avg: 1,
            dc_notch: false,
            zs_time: 0.01,
            zs_trigger: None,
        });
        let mut whole = None;
        for _ in 0..400 {
            let frequency = *tuned.lock();
            w.process(IqBlock {
                samples: vec![C32::new(0.01, 0.0); 16_384],
                raw: Vec::new(),
                frequency,
                rate: 20_000_000,
                jumped: false,
                lost: false,
            });
            if let Some(f) = status.lock().frames.drain(..).find(|f| f.complete) {
                whole = Some(f.db);
            }
        }
        let db = whole.expect("a complete sweep");
        let n = db.len();
        assert!(db[..n * 2 / 5].iter().any(|&v| v > -50.0), "the half within reach");
        assert!(db[n * 3 / 5..].iter().all(|&v| v == -150.0), "the half out of reach");
        assert!(status.lock().error.is_some());
    }
}
