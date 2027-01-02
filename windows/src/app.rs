//! The application: window layout, settings, and the link between the UI and the engine.
//!
//! egui is an *immediate-mode* UI: there are no widget objects. Every frame (`eframe::App::ui`)
//! the whole window is rebuilt from `RfaApp`'s fields, and a widget's return value says whether
//! it was clicked/changed this frame. So the app's state lives entirely in [`RfaApp`]:
//! * `s`: the persisted [`Settings`] (widgets edit it directly; saved by `autosave_settings`).
//! * Engine status snapshot (`running`, `fm`, `rds`, `dab`, ...): copied from the engine's
//!   shared `Status` once per frame by `poll_status`, so drawing never holds the lock.
//! * `last_*`: what was last sent to the engine. `sync_engine` compares the settings against
//!   these and sends a `Cmd` only when something changed, so widgets don't need callbacks.
//! * Scan state machines (DAB `scan`, FM `fm_scan`), advanced a little every frame.
//!
//! Per-frame order (see `ui` at the bottom): poll status → keyboard → audio health → source
//! reconnect → autosave → scan steps → draw panels → `sync_engine`.

use crate::audio::{AudioOut, AudioShared};
use crate::dab::model::{self, DabScanState, DabState, SavedEnsemble};
use crate::engine::{Cmd, DemodParams, Engine, FmStats, RdsStats, RecordingInfo};
use crate::rds::RdsStation;
use crate::settings::{Mode, Settings, SourceConfig, SourceKind};
use crate::ui::freq::{frequency_display, parse_frequency};
use crate::ui::spectrum::{Action, SpectrumView, ViewParams};
use eframe::egui::{self, Color32, RichText};
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SideTab {
    Source,
    Demod,
    Display,
    Recording,
    Bookmarks,
    Measure,
}

/// DAB scan steps per channel: wait for the tune to take effect, wait for OFDM sync (4 s),
/// wait for ensemble name and services (10 s), then collect for 2.5 s and move on.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ScanPhase {
    Tuning,
    WaitSync,
    WaitInfo,
    Collect,
}

#[allow(dead_code)]
/// A DAB Band III scan in progress.
pub struct Scan {
    pub channels: Vec<model::DabChannel>,
    /// Channel being scanned (index into `channels`).
    pub index: usize,
    pub phase: ScanPhase,
    /// Start of the current phase (seconds since app start); timeouts count from here.
    pub t0: f64,
    pub previous_channel: String,
    /// false when this step's channel was already tuned, so no fresh tune will come
    pub retune: bool,
}

pub struct RfaApp {
    pub s: Settings,
    pub engine: Engine,
    pub audio: Arc<AudioShared>,
    pub audio_out: Option<AudioOut>,
    pub audio_error: Option<String>,
    pub view: SpectrumView,
    pub tab: SideTab,
    // engine status snapshot
    pub running: bool,
    pub error: Option<String>,
    pub description: String,
    /// pause, jump and loop, while an IQ file plays
    pub playback: Option<Arc<crate::source::file::Playback>>,
    pub gains: Vec<i32>,
    pub channel_db: f32,
    pub squelch_open: bool,
    pub load: f32,
    pub sample_rate: u32,
    pub input_db: f32,
    pub recording: Option<RecordingInfo>,
    pub last_recording: Option<RecordingInfo>,
    pub fm: FmStats,
    pub rds: Option<RdsStation>,
    pub rds_stats: RdsStats,
    pub mpx: Vec<f32>,
    pub dab: Option<DabState>,
    /// LAB mode snapshot from the engine
    pub lab: Option<crate::dsp::lab::LabStatus>,
    pub last_lab: Option<crate::dsp::lab::LabParams>,
    /// (frames identical to what ADF Lab sent, frames compared) and frames already counted
    pub lab_match: (u64, u64),
    pub lab_seen_frames: u64,
    /// ADF Lab link
    pub link: crate::link::Link,
    pub link_status: crate::link::LinkStatus,
    /// Measure tab
    pub meas: crate::measure::Measurements,
    pub meas_ignore_dc: bool,
    pub meas_hold: bool,
    meas_hold_buf: Vec<f32>,
    meas_hold_t: f64,
    pub peak_track: crate::measure::PeakTrack,
    pub dab_error: Option<String>,
    pub overflows: u64,
    // what was sent to the engine last
    last_src: Option<SourceConfig>,
    /// (mode, width, channel freq, stereo, de-emphasis µs, rds) as a tuple so a single `!=`
    /// detects any change
    last_demod: Option<(Mode, u32, u64, bool, u32, bool)>,
    last_disp: (usize, usize, u32),
    last_sq: (bool, i32),
    last_mpx_view: bool,
    // UI state
    pub freq_input: String,
    pub bookmark_name: String,
    pub show_rds_window: bool,
    pub show_dab_window: bool,
    pub dab_tab: usize,
    /// takes a Wi-Fi packet apart, see `ui::microscope`
    pub microscope: crate::ui::microscope::Microscope,
    pub show_about: bool,
    pub show_licenses: bool,
    pub show_help: bool,
    pub scan: Option<Scan>,
    pub scan_state: DabScanState,
    /// Uploaded slideshow texture and the `slide_serial` it was made from.
    pub slide_tex: Option<(u32, egui::TextureHandle)>,
    pub rtl_devices: Vec<String>,
    pub audio_devices: Vec<String>,
    /// Sample rate to restore when leaving DAB (which forces 2.048 Msps).
    pub rate_before_dab: Option<u32>,
    /// Sample rate to restore when leaving SA (whose automatic rate changes it).
    pub rate_before_sa: Option<u32>,
    /// Sample rate and frequency to restore when leaving WIFI/BT (which force 20 Msps).
    pub before_wireless: Option<(u32, u64)>,
    /// WIFI / BT snapshots from the engine
    pub wifi: Option<crate::wireless::WifiStatus>,
    pub ble: Option<crate::wireless::BleStatus>,
    /// SA mode: analyser state from the engine and the latest zero-span trace (calibrated)
    pub sa_info: Option<crate::sa::SaInfo>,
    pub sa_time: Option<crate::sa::TimeTrace>,
    /// CATV mode: the engine's sweep / probe / lock results (copied when they change)
    pub catv: Option<crate::catv::CatvStatus>,
    /// ADS-B and PAGER modes: what the engine received (copied when it changes)
    pub adsb: Option<crate::adsb::AdsbStatus>,
    pub adsb_selected: Option<u32>,
    /// AIS mode: the same for ships; `ais_zoom` enlarges the map
    pub ais: Option<crate::ais::AisStatus>,
    pub ais_selected: Option<u32>,
    pub ais_zoom: f64,
    pub pager: Option<crate::pager::PagerStatus>,
    pub pager_search: String,
    /// ISM mode, with the search box, the row clicked on, and the device picked among the smart home devices
    pub ism: Option<crate::ism::IsmStatus>,
    pub ism_search: String,
    pub ism_selected: Option<crate::ism::Id>,
    pub home_selected: Option<crate::home::Device>,
    /// Zigbee band of ISM, with the device picked and the last settings sent
    pub zigbee: Option<crate::zigbee::ZigbeeStatus>,
    pub zigbee_selected: Option<crate::zigbee::Device>,
    last_zigbee: Option<(u8, u32)>,
    /// SLOW mode: what the engine worked out, its waterfall as a picture, the true frequency typed
    /// BALLOON mode, with the balloon picked, and since when this part of the band is listened to
    pub balloon: Option<crate::sonde::SondeStatus>,
    pub balloon_selected: Option<u64>,
    balloon_since: f64,
    pub slow: Option<crate::slow::SlowStatus>,
    pub slow_view: crate::ui::slow::View,
    last_slow: Option<crate::slow::SlowConfig>,
    /// the public lists of web receivers, and their window
    pub receivers: crate::ui::receivers::Window,
    last_adsb_home: Option<(f64, f64)>,
    last_sa: Option<crate::sa::SaParams>,
    last_wireless: Option<crate::wireless::WirelessParams>,
    pub start_time: std::time::Instant,
    pub toast: Option<(String, f64)>,
    pub pty_rbds: bool,
    /// the part of the window that is enlarged for now, and the mode that was chosen in
    pub enlarged: crate::ui::layout::Enlarged,
    pub enlarged_in: Mode,
    applied_dark: Option<bool>,
    /// when the title bar colours were last set (see `window::color_title_bar`)
    title_bar_set: Option<std::time::Instant>,
    /// --scan N: scans still to run automatically, LNA step between them, quit when done
    pub auto_scans: u32,
    auto_lna_step: i32,
    pub auto_quit: bool,
    /// When the next automatic scan starts; −1 means "close the app now".
    pub auto_next_at: f64,
    pub fm_scan: Option<crate::fmscan::FmScan>,
    pub fm_scan_status: crate::fmscan::FmScanStatus,
    pub show_fm_window: bool,
    /// Airband window: what was heard, the rows shown, the watch while it runs, text fields
    pub airband: crate::airband::Listener,
    pub airband_rows: crate::airband::Rows,
    pub airband_watch: Option<crate::airband::Watch>,
    pub show_airband: bool,
    /// --airband-watch: start the watch at the first frame
    pub auto_airband: bool,
    /// the window is minimised or covered
    hidden: bool,
    pub airband_code: String,
    pub airband_own: (String, String),
    auto_fm_scan: bool,
    audio_retry_at: f64,
    next_settings_check: f64,
    /// JSON of the settings as last written; a save happens only when this differs.
    saved_settings: String,
    /// Source stopped by itself (e.g. USB reset after sleep): restart it at this time
    reconnect_at: Option<f64>,
    reconnect_tries: u32,
    /// when the last try was made
    reconnected_at: f64,
    /// Stop was pressed but the engine has not yet reported `running = false`. `Cmd::Stop`
    /// is handled asynchronously (stopping an RTL-SDR can take a few hundred ms while the
    /// driver cancels its USB transfers), so until then the shared status still says
    /// running and must not switch the app back to "running" (that made Stop need two presses).
    stop_pending: bool,
    /// (audio callback count, when it last changed): detects a stream that stopped silently.
    audio_watch: (u32, f64),
    next_default_check: f64,
}

/// The window and taskbar icon while the app runs. File Explorer shows assets/etherlark.ico
/// instead, which build.rs puts into the exe.
pub fn icon() -> egui::IconData {
    let img = image::load_from_memory(include_bytes!("../assets/etherlark-64.png"))
        .expect("the built-in icon is a valid PNG")
        .into_rgba8();
    let (width, height) = img.dimensions();
    egui::IconData {
        rgba: img.into_raw(),
        width,
        height,
    }
}

impl RfaApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        crate::ui::layout::add_symbols(&cc.egui_ctx);
        // settings.json (written on every change) wins over eframe's store
        // Option chain: each step yields None on failure (no dir, no file, not JSON at all),
        // falling through to eframe's stored copy and finally to the defaults.
        let mut s: Settings = crate::config_dir()
            .and_then(|d| {
                let js = std::fs::read_to_string(d.join("settings.json")).ok()?;
                let (s, complete) = Settings::read(&js)?;
                if !complete {
                    // the next save drops what this version doesn't know: keep it for the other one
                    let _ = std::fs::write(d.join("settings-other-version.json"), &js);
                }
                Some(s)
            })
            .or_else(|| cc.storage.and_then(|st| eframe::get_value(st, "settings")))
            .unwrap_or_default();
        crate::folders::move_old_recordings(&mut [&mut s.source.file_path, &mut s.record_dir]);
        let audio = AudioShared::new();
        let ctx = cc.egui_ctx.clone();
        // the engine wakes the UI (request_repaint) when it publishes new status
        let engine = Engine::spawn(audio.clone(), move || ctx.request_repaint());
        let (audio_out, audio_error) = match AudioOut::open(audio.clone(), &s.audio_device) {
            Ok(a) => (Some(a), None),
            Err(e) => (None, Some(e)),
        };
        let mut style = (*cc.egui_ctx.global_style()).clone();
        style.spacing.item_spacing = egui::vec2(8.0, 6.0);
        style.spacing.button_padding = egui::vec2(8.0, 4.0);
        cc.egui_ctx.set_global_style(style);
        let mut app = Self {
            engine,
            audio,
            audio_out,
            audio_error,
            view: SpectrumView::new(),
            tab: SideTab::Source,
            running: false,
            error: None,
            description: String::new(),
            playback: None,
            gains: Vec::new(),
            channel_db: -150.0,
            squelch_open: true,
            load: 0.0,
            sample_rate: 0,
            input_db: -100.0,
            recording: None,
            last_recording: None,
            fm: FmStats::default(),
            rds: None,
            rds_stats: RdsStats::default(),
            mpx: Vec::new(),
            dab: None,
            lab: None,
            last_lab: None,
            lab_match: (0, 0),
            lab_seen_frames: 0,
            link: crate::link::Link::spawn(),
            link_status: Default::default(),
            meas: Default::default(),
            meas_ignore_dc: true,
            meas_hold: false,
            meas_hold_buf: Vec::new(),
            meas_hold_t: 0.0,
            peak_track: crate::measure::PeakTrack::new(20.0),
            dab_error: None,
            overflows: 0,
            last_src: None,
            last_demod: None,
            last_disp: (0, 0, 0),
            last_sq: (false, 0),
            last_mpx_view: false,
            freq_input: String::new(),
            bookmark_name: String::new(),
            show_rds_window: false,
            show_dab_window: false,
            dab_tab: 0,
            microscope: Default::default(),
            show_about: false,
            show_licenses: false,
            show_help: false,
            scan: None,
            scan_state: DabScanState {
                found: s.dab_ensembles.clone(),
                ..Default::default()
            },
            slide_tex: None,
            rtl_devices: crate::source::rtlsdr::list_devices(),
            audio_devices: crate::audio::output_device_names(),
            rate_before_dab: None,
            rate_before_sa: None,
            before_wireless: None,
            wifi: None,
            ble: None,
            sa_info: None,
            sa_time: None,
            catv: None,
            adsb: None,
            adsb_selected: None,
            ais: None,
            ais_selected: None,
            ais_zoom: 1.0,
            pager: None,
            pager_search: String::new(),
            ism: None,
            ism_search: String::new(),
            ism_selected: None,
            zigbee: None,
            zigbee_selected: None,
            last_zigbee: None,
            home_selected: None,
            balloon: None,
            balloon_selected: None,
            balloon_since: 0.0,
            slow: None,
            slow_view: Default::default(),
            last_slow: None,
            receivers: Default::default(),
            last_adsb_home: None,
            last_sa: None,
            last_wireless: None,
            start_time: std::time::Instant::now(),
            toast: None,
            pty_rbds: false,
            enlarged: Default::default(),
            enlarged_in: Mode::Off,
            applied_dark: None,
            title_bar_set: None,
            auto_scans: 0,
            auto_lna_step: 0,
            auto_quit: false,
            auto_next_at: 0.0,
            fm_scan: None,
            fm_scan_status: Default::default(),
            show_fm_window: false,
            airband: crate::airband::Listener::load(),
            airband_rows: Default::default(),
            airband_watch: None,
            show_airband: false,
            auto_airband: false,
            hidden: false,
            airband_code: String::new(),
            airband_own: Default::default(),
            auto_fm_scan: false,
            audio_retry_at: 0.0,
            next_settings_check: 0.0,
            saved_settings: String::new(),
            reconnect_at: None,
            reconnect_tries: 0,
            reconnected_at: 0.0,
            stop_pending: false,
            audio_watch: (0, 0.0),
            next_default_check: 5.0,
            s,
        };
        app.engine
            .send(Cmd::DabRemembered(app.s.dab_last_service.clone()));
        let start = app.apply_args();
        app.sync_engine(true);
        if start {
            app.start();
        }
        app
    }

    /// Command line: [IQ file] [--file PATH] [--mode wfm|am|nfm|usb|lsb|cw|dab|adsb|ais|pager|ism|zigbee|balloon|slow|off] [--freq HZ|97.3M]
    /// [--dab-channel 12C] [--start] [--microscope | --microscope-example NUMBER | --microscope-file PATH]. Opening an IQ file (e.g. by dropping it on the exe) plays it.
    fn apply_args(&mut self) -> bool {
        let args: Vec<String> = std::env::args().skip(1).collect();
        let mut start = false;
        let mut i = 0;
        while i < args.len() {
            let a = args[i].as_str();
            let next = args.get(i + 1).cloned();
            match a {
                "--file" => {
                    if let Some(p) = next {
                        self.s.source.kind = SourceKind::File;
                        self.s.source.file_path = p;
                        i += 1;
                    }
                }
                "--mode" => {
                    if let Some(m) = next {
                        // older versions had modes with these names
                        let m = if matches!(m.to_lowercase().as_str(), "remote" | "sensor" | "home") { "ism".into() } else { m };
                        // "dab" for DAB+, "adsb" for ADS-B
                        let plain = |s: &str| s.replace(['+', '-'], "");
                        let button = Mode::ALL.iter().copied().find(|x| plain(x.name()).eq_ignore_ascii_case(&plain(&m)));
                        // a band of ISM, without a button
                        let zigbee = m.eq_ignore_ascii_case("zigbee").then_some(Mode::Zigbee);
                        if let Some(mode) = button.or(zigbee) {
                            self.s.mode = mode;
                        }
                        i += 1;
                    }
                }
                "--freq" => {
                    if let Some(f) = next.as_deref().and_then(parse_frequency) {
                        self.s.channel_freq = f;
                        self.s.slow.freq = f;
                        self.s.ism.freq = crate::ism::preset(f);
                        i += 1;
                    }
                }
                "--dab-channel" => {
                    if let Some(c) = next {
                        self.s.dab_channel = c.to_ascii_uppercase();
                        i += 1;
                    }
                }
                "--start" => start = true,
                "--microscope" => self.microscope.open = true,
                "--microscope-example" => {
                    if let Some(n) = next.as_deref().and_then(|x| x.parse().ok()) {
                        self.microscope.open = true;
                        self.microscope.open_example(n);
                    }
                    i += 1;
                }
                "--airband" => self.show_airband = true,
                "--airband-watch" => {
                    self.show_airband = true;
                    self.auto_airband = true;
                }
                "--microscope-file" => {
                    if let Some(p) = next {
                        let threshold = self.s.wireless.threshold_db;
                        let path = std::path::Path::new(&p);
                        self.microscope.open_recording(path, &self.s.source, threshold);
                        i += 1;
                    }
                }
                "--scan" => {
                    self.auto_scans = next.as_deref().and_then(|x| x.parse().ok()).unwrap_or(1);
                    self.auto_next_at = 3.0;
                    self.s.mode = Mode::Dab;
                    start = true;
                    i += 1;
                }
                "--scan-lna-step" => {
                    self.auto_lna_step = next.as_deref().and_then(|x| x.parse().ok()).unwrap_or(0);
                    i += 1;
                }
                "--quit-after-scan" => self.auto_quit = true,
                "--fm-scan" => {
                    self.auto_fm_scan = true;
                    self.auto_next_at = 3.0;
                    self.s.mode = Mode::Wfm;
                    self.show_fm_window = true;
                    start = true;
                }
                other if !other.starts_with("--") && std::path::Path::new(other).is_file() => {
                    self.s.source.kind = SourceKind::File;
                    self.s.source.file_path = other.to_string();
                    start = true;
                }
                _ => {}
            }
            i += 1;
        }
        start
    }

    pub fn now(&self) -> f64 {
        self.start_time.elapsed().as_secs_f64()
    }

    pub fn reopen_audio(&mut self) {
        self.audio_out = None;
        match AudioOut::open(self.audio.clone(), &self.s.audio_device) {
            Ok(a) => {
                self.audio_out = Some(a);
                self.audio_error = None;
            }
            Err(e) => self.audio_error = Some(e),
        }
    }

    /// Rebuilds the audio stream after the device changed or went away (WASAPI invalidates it),
    /// retrying every 2 s while it fails.
    fn check_audio(&mut self) {
        let mut failed = self
            .audio
            .stream_failed
            .load(std::sync::atomic::Ordering::Relaxed);
        // a stream that silently stopped calling back (seen after sleep/wake) counts as failed
        let n = self
            .audio
            .callbacks
            .load(std::sync::atomic::Ordering::Relaxed);
        let now = self.now();
        if n != self.audio_watch.0 || self.audio_out.is_none() {
            self.audio_watch = (n, now);
        } else if now - self.audio_watch.1 > 3.0 {
            crate::log_line("audio output stalled (no callbacks for 3 s), reopening");
            self.audio_watch = (n, now);
            failed = true;
        }
        // "System default" is opened as a concrete device, so follow the default when it changes
        // (e.g. after wake the monitor's HDMI audio returns a few seconds after the fallback).
        if self.s.audio_device.is_empty() && now >= self.next_default_check {
            self.next_default_check = now + 3.0;
            if let (Some(def), Some(out)) =
                (crate::audio::default_device_name(), self.audio_out.as_ref())
            {
                if def != out.device_name {
                    crate::log_line(&format!("default output changed to {def}, reopening"));
                    failed = true;
                    self.audio_retry_at = 0.0;
                }
            }
        }
        let missing = self.audio_out.is_none();
        if (failed || missing) && self.now() >= self.audio_retry_at {
            self.audio_retry_at = self.now() + 2.0;
            self.reopen_audio();
            match &self.audio_error {
                None => crate::log_line("audio output reopened"),
                Some(e) if !missing || failed => {
                    crate::log_line(&format!("audio reopen failed: {e}"))
                }
                _ => {}
            }
        }
    }

    /// Writes the settings to %APPDATA%\\Etherlark\\settings.json whenever they change, so they
    /// survive even if the app is killed or eframe's own store isn't written.
    fn autosave_settings(&mut self) {
        if self.now() < self.next_settings_check {
            return;
        }
        self.next_settings_check = self.now() + 2.0;
        let Ok(js) = serde_json::to_string_pretty(&self.s) else {
            return;
        };
        if js == self.saved_settings {
            return;
        }
        // write to a temp file and rename: a crash mid-write can't leave a truncated file
        if let Some(dir) = crate::config_dir() {
            let tmp = dir.join("settings.json.tmp");
            if std::fs::write(&tmp, &js).is_ok()
                && std::fs::rename(&tmp, dir.join("settings.json")).is_ok()
            {
                self.saved_settings = js;
            }
        }
    }

    pub fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), self.now() + 4.0));
    }

    // ------------------------------------------------------------------ engine link

    /// The channel frequency the demodulator uses.
    pub fn channel_freq(&self) -> u64 {
        match self.s.mode {
            Mode::Dab => model::channel_by_name(&self.s.dab_channel)
                .map(|c| c.freq)
                .unwrap_or(227_360_000),
            Mode::Wifi => crate::dsp::wifi::channel_freq(self.wifi_channel_now()),
            Mode::Bt => crate::wireless::bt_freq(self.ble_channel_now()),
            Mode::Sa => self.s.sa.center,
            Mode::Catv => self.s.catv.lock_freq,
            Mode::Adsb => crate::adsb::FREQ,
            Mode::Ais => crate::ais::FREQ,
            Mode::Pager => self.s.pager.freq,
            Mode::Ism => self.s.ism.freq,
            // while all are taken in turn: one of those being received
            Mode::Zigbee => match (self.s.zigbee.channel, &self.zigbee) {
                (crate::zigbee::ALL, Some(z)) if z.center > 0.0 => z.center as u64 - 2_500_000,
                (crate::zigbee::ALL, _) => crate::zigbee::tune(crate::zigbee::ALL, 0) - 2_500_000,
                (c, _) => crate::zigbee::freq(c) as u64,
            },
            Mode::Balloon => self.s.balloon.freq,
            Mode::Slow => self.s.slow.freq,
            _ => self.s.channel_freq,
        }
    }

    /// Wi-Fi channel being received (the scan's current one while scanning).
    pub fn wifi_channel_now(&self) -> u8 {
        match &self.wifi {
            Some(w) if self.s.wireless.wifi_scan && w.channel > 0 => w.channel,
            _ => self.wireless_params().channel_at(0),
        }
    }
    /// BLE advertising channel, classic Bluetooth range or Logitech range being received.
    pub fn ble_channel_now(&self) -> u8 {
        let first = self.wireless_params().channel_at(0);
        match &self.ble {
            // just after a change to another kind, the status is still of the old one
            Some(b)
                if crate::wireless::is_cycle(self.s.wireless.ble_channel)
                    && crate::wireless::bt_channels(first).contains(&b.channel) =>
            {
                b.channel
            }
            _ => first,
        }
    }

    pub fn wireless_params(&self) -> crate::wireless::WirelessParams {
        let w = &self.s.wireless;
        crate::wireless::WirelessParams {
            mode: self.s.mode.wireless().unwrap_or(crate::wireless::Mode::Bt),
            wifi_channel: if w.wifi_band5 {
                w.wifi_channel5
            } else {
                w.wifi_channel.clamp(1, 13)
            },
            wifi_band5: w.wifi_band5,
            wifi_scan: w.wifi_scan,
            wifi_dwell_ms: w.wifi_dwell_ms.clamp(100, 5000),
            threshold_db: w.threshold_db,
            ble_channel: w.ble_channel,
            ble_dwell_ms: w.ble_dwell_ms.clamp(200, 20_000),
            from_file: self.s.source.kind == SourceKind::File,
        }
    }

    /// WIFI/BT need 20 Msps, centred on the channel (BT: 5 MHz below it).
    fn prepare_wireless_tuning(&mut self) {
        if self.s.source.kind == SourceKind::File {
            return;
        }
        if self.before_wireless.is_none() {
            self.before_wireless = Some((self.s.source.sample_rate, self.s.source.frequency));
        }
        self.s.source.sample_rate = crate::wireless::RATE;
        let p = self.wireless_params();
        self.s.source.frequency = p.tune_freq(p.channel_at(0));
    }

    /// Sends the engine whatever changed in the settings since the last call (or everything
    /// with `force`). Called at the end of every frame.
    fn sync_engine(&mut self, force: bool) {
        let dp = (
            self.s.mode,
            self.s.width(self.s.mode),
            self.channel_freq(),
            self.s.wfm_stereo,
            self.s.deemphasis_us as u32,
            self.s.rds_enabled,
        );
        if force || self.last_demod != Some(dp) {
            self.engine.send(Cmd::Demod(DemodParams {
                mode: dp.0,
                width: dp.1,
                channel_freq: dp.2,
                stereo: dp.3,
                deemphasis_us: self.s.deemphasis_us,
                rds: dp.5,
            }));
            self.last_demod = Some(dp);
        }
        let d = &self.s.display;
        let disp = (d.fft_size, d.averaging, d.frame_rate);
        if force || disp != self.last_disp {
            self.engine.send(Cmd::Display {
                fft_size: disp.0,
                averaging: disp.1,
                frame_rate: disp.2,
            });
            self.last_disp = disp;
        }
        let sq = (self.s.squelch_enabled, (self.s.squelch_db * 10.0) as i32);
        if force || sq != self.last_sq {
            self.engine.send(Cmd::Squelch {
                enabled: self.s.squelch_enabled,
                db: self.s.squelch_db,
            });
            self.last_sq = sq;
        }
        if self.running && self.last_src.as_ref() != Some(&self.s.source) {
            self.engine.send(Cmd::Source(self.s.source.clone()));
            self.last_src = Some(self.s.source.clone());
        }
        let mpx_view = self.show_rds_window && self.s.mode == Mode::Wfm;
        if mpx_view != self.last_mpx_view {
            self.engine.send(Cmd::MpxView(mpx_view));
            self.last_mpx_view = mpx_view;
        }
        let l = &self.s.lab;
        let lp = crate::dsp::lab::LabParams {
            modulation: l.modulation,
            baud: l.baud,
            baud_auto: l.baud_auto,
            window_s: l.window_s,
            trigger: l.trigger,
            width: self.s.width(Mode::Lab),
        };
        if force || self.last_lab.as_ref() != Some(&lp) {
            self.engine.send(Cmd::Lab(lp.clone()));
            self.last_lab = Some(lp);
        }
        if self.s.mode == Mode::Sa {
            if let Some(r) = self.sa_auto_rate() {
                if r != self.s.source.sample_rate {
                    if self.rate_before_sa.is_none() {
                        self.rate_before_sa = Some(self.s.source.sample_rate);
                    }
                    self.s.source.sample_rate = r;
                }
            }
            let sp = self.sa_params();
            if force || self.last_sa.as_ref() != Some(&sp) {
                self.engine.send(Cmd::Analyzer(sp.clone()));
                self.last_sa = Some(sp);
            }
            self.view.set_trace_modes(self.s.sa.traces);
        } else {
            self.view.set_trace_modes([
                crate::settings::TraceMode::Clear,
                crate::settings::TraceMode::Off,
                crate::settings::TraceMode::Off,
            ]);
        }
        if matches!(self.s.mode, Mode::Wifi | Mode::Bt) {
            let wp = self.wireless_params();
            if force || self.last_wireless.as_ref() != Some(&wp) {
                // a fixed channel: keep the source settings on it (the engine retunes while scanning)
                if !wp.scanning() && self.s.source.kind != SourceKind::File {
                    self.s.source.frequency = wp.tune_freq(wp.channel_at(0));
                }
                self.engine.send(Cmd::Wireless(wp.clone()));
                self.last_wireless = Some(wp);
            }
        }
        if force || self.last_slow.as_ref() != Some(&self.s.slow) {
            self.engine.send(Cmd::Slow(self.s.slow.clone()));
            self.last_slow = Some(self.s.slow.clone());
        }
        let z = &self.s.zigbee;
        if force || self.last_zigbee != Some((z.channel, z.dwell_ms)) {
            self.last_zigbee = Some((z.channel, z.dwell_ms));
            let dwell = std::time::Duration::from_millis(z.dwell_ms.clamp(200, 60_000) as u64);
            self.engine.send(Cmd::Zigbee(z.channel, dwell));
        }
        if force || self.last_adsb_home != self.s.adsb.home {
            self.engine.send(Cmd::AdsbHome(self.s.adsb.home));
            self.last_adsb_home = self.s.adsb.home;
        }
        self.link.configure(self.s.lab.link, &self.s.lab.link_host);
        self.link_status = self.link.status();
        self.audio.set_volume(self.s.volume);
        self.audio.set_muted(self.s.muted);
    }

    pub fn start(&mut self) {
        if self.s.source.kind == SourceKind::Kiwi && !self.s.mode.narrow() {
            self.toast(format!("{} needs more bandwidth than a web receiver sends. Choose another mode.", self.s.mode.name()));
            return;
        }
        if self.s.source.kind == SourceKind::File {
            let (f, r, fmt) = crate::source::file::parse_file_name(&self.s.source.file_path);
            if let Some(f) = f {
                self.s.source.file_frequency = f;
            }
            if let Some(r) = r {
                self.s.source.file_rate = r;
            }
            if let Some(fmt) = fmt {
                self.s.source.file_format = fmt;
            }
            self.s.source.frequency = self.s.source.file_frequency;
            self.s.source.sample_rate = self.s.source.file_rate;
        }
        if self.s.source.kind == SourceKind::Kiwi && !self.s.source.kind.sample_rates().contains(&self.s.source.sample_rate) {
            self.s.source.sample_rate = self.s.source.kind.default_rate();
        }
        if self.s.mode == Mode::Dab {
            self.prepare_dab_tuning();
        } else if matches!(self.s.mode, Mode::Wifi | Mode::Bt) {
            self.prepare_wireless_tuning();
            // before the source starts: the decoder must know from the first block on whether it
            // reads a file
            let wp = self.wireless_params();
            self.engine.send(Cmd::Wireless(wp.clone()));
            self.last_wireless = Some(wp);
        } else if self.s.mode == Mode::Catv {
            self.prepare_catv();
        } else if self.s.mode == Mode::Adsb {
            self.prepare_adsb();
        } else if self.s.mode == Mode::Ais {
            self.prepare_ais();
        } else if self.s.mode == Mode::Ism {
            self.prepare_ism();
        } else if self.s.mode == Mode::Zigbee {
            self.prepare_zigbee();
        } else if self.s.mode == Mode::Balloon {
            self.prepare_balloon();
        } else {
            self.ensure_channel_in_band();
        }
        self.stop_pending = false;
        self.engine.send(Cmd::Start(self.s.source.clone()));
        self.last_src = Some(self.s.source.clone());
        self.view.clear();
        self.running = true;
        self.error = None;
    }

    pub fn stop(&mut self) {
        if self.fm_scan.is_some() {
            self.stop_fm_scan(false);
        }
        self.reconnect_at = None;
        self.reconnect_tries = 0;
        self.stop_pending = true;
        self.engine.send(Cmd::Stop);
        self.running = false;
        self.scan = None;
        self.scan_state.running = false;
        self.stop_airband_watch();
    }

    pub fn toggle_run(&mut self) {
        if self.running {
            self.stop()
        } else {
            self.start()
        }
    }

    /// Copies the engine's shared status into the app (lock held only for the copy), then
    /// feeds the new spectrum frames to the waterfall and the FM survey.
    fn poll_status(&mut self, ctx: &egui::Context) {
        // clone the Arc first so the guard borrows a local, not `self`, leaving self mutable
        let st = self.engine.status.clone();
        let mut st = st.lock();
        // take ownership of the queued frames, leaving the engine's queue empty
        let frames: Vec<_> = st.frames.drain(..).collect();
        let was_running = self.running;
        let mut retune = false;
        if self.stop_pending {
            // the user stopped the source: stay stopped whatever the stale status says, and
            // ignore the "source stopped" error the driver thread may raise while shutting down
            // (it must not trigger an auto-reconnect)
            self.running = false;
            if !st.running {
                self.stop_pending = false;
            }
            st.error = None;
        } else {
            self.running = st.running || (self.running && st.error.is_none());
        }
        if !st.running && st.error.is_some() {
            self.running = false;
        }
        if !st.running && st.error.is_some() {
            if let Some(e) = &st.error {
                crate::log_line(&format!("source error: {e}"));
            }
            // a live SDR that stops by itself (USB reset on sleep/wake, brief unplug): keep retrying
            let web = self.s.source.kind == SourceKind::Kiwi;
            // somebody else's receiver: only after a lost connection, never after a refusal, and not
            // for ever
            let lost = st.error.as_deref().is_some_and(|e| {
                e.starts_with("The source stopped") || self.reconnect_tries > 0 && e.contains("could not connect")
            });
            let again = !web || lost && self.reconnect_tries < 3;
            if (was_running || self.reconnect_at.is_some())
                && self.s.source.kind != SourceKind::File
                && again
            {
                self.reconnect_tries += 1;
                let delay = if web { 15.0 * self.reconnect_tries as f64 } else if self.reconnect_tries <= 5 { 2.0 } else { 5.0 };
                self.reconnect_at = Some(self.start_time.elapsed().as_secs_f64() + delay);
            }
        } else if st.running
            && self.reconnect_at.is_none()
            && self.reconnect_tries > 0
            && !frames.is_empty()
            // one that drops the connection again and again isn't bothered for ever
            && (self.s.source.kind != SourceKind::Kiwi || self.start_time.elapsed().as_secs_f64() > self.reconnected_at + 60.0)
        {
            crate::log_line(&format!(
                "source running again after {} attempt(s)",
                self.reconnect_tries
            ));
            self.reconnect_tries = 0;
        }
        if st.error != self.error && st.error.is_some() {
            self.error = st.error.clone();
        }
        // the error is consumed (shown once in the status bar)
        st.error = None;
        self.description = st.description.clone();
        self.playback = st.playback.clone();
        self.gains = st.gains.clone();
        self.channel_db = st.channel_db;
        self.squelch_open = st.squelch_open;
        self.load = st.load;
        self.sample_rate = st.sample_rate;
        self.input_db = st.input_level_db;
        self.recording = st.recording.clone();
        if let Some(e) = st.recording_error.take() {
            self.error = Some(e);
        }
        if let Some(fin) = st.recording_finished.take() {
            self.last_recording = Some(fin.clone());
            self.toast = Some((
                format!(
                    "Recording saved: {} ({:.1} MB)",
                    fin.path,
                    fin.bytes as f64 / 1e6
                ),
                self.start_time.elapsed().as_secs_f64() + 6.0,
            ));
        }
        self.fm = st.fm.clone();
        self.rds = st.rds.clone();
        self.rds_stats = st.rds_stats.clone();
        if !st.mpx_spectrum.is_empty() {
            self.mpx = st.mpx_spectrum.clone();
        }
        self.dab = st.dab.clone();
        match (&st.lab, &self.lab) {
            (Some(n), Some(o)) if n.serial == o.serial => {}
            _ => self.lab = st.lab.clone(),
        }
        let wl = st.wireless.lock();
        match (&wl.wifi, &self.wifi) {
            (Some(n), Some(o)) if n.serial == o.serial => {}
            _ => self.wifi = wl.wifi.clone(),
        }
        match (&wl.ble, &self.ble) {
            (Some(n), Some(o)) if n.serial == o.serial => {}
            _ => self.ble = wl.ble.clone(),
        }
        drop(wl);
        self.sa_info = st.sa_info.clone();
        match (&st.catv, &self.catv) {
            (Some(a), Some(b)) if a.serial == b.serial => {}
            _ => self.catv = st.catv.clone(),
        }
        match (&st.adsb, &self.adsb) {
            (Some(a), Some(b)) if a.serial == b.serial => {}
            _ => self.adsb = st.adsb.clone(),
        }
        match (&st.ais, &self.ais) {
            (Some(a), Some(b)) if a.serial == b.serial => {}
            _ => self.ais = st.ais.clone(),
        }
        match (&st.pager, &self.pager) {
            (Some(a), Some(b)) if a.serial == b.serial => {}
            _ => self.pager = st.pager.clone(),
        }
        match (&st.ism, &self.ism) {
            (Some(a), Some(b)) if a.serial == b.serial => {}
            _ => self.ism = st.ism.clone(),
        }
        match (&st.zigbee, &self.zigbee) {
            (Some(a), Some(b)) if a.serial == b.serial => {}
            _ => self.zigbee = st.zigbee.clone(),
        }
        match (&st.balloon, &self.balloon) {
            (Some(a), Some(b)) if a.serial == b.serial => {}
            _ => self.balloon = st.balloon.clone(),
        }
        match (&st.slow, &self.slow) {
            (Some(a), Some(b)) if a.serial == b.serial => {}
            _ => self.slow = st.slow.clone(),
        }
        // a web receiver decides its own rate: take it over
        if self.s.source.kind == SourceKind::Kiwi && st.running && !frames.is_empty() {
            let r = st.sample_rate;
            if r != self.s.source.sample_rate {
                self.s.source.sample_rate = r;
                retune = true;
            }
        }
        let cal = self.sa_cal();
        match (&st.sa_time, &self.sa_time) {
            (Some(n), Some(o)) if n.serial == o.serial => {}
            (Some(n), _) => {
                let mut t = n.clone();
                t.db.iter_mut().for_each(|v| *v += cal);
                t.mean_db += cal;
                self.sa_time = Some(t);
            }
            (None, _) => self.sa_time = None,
        }
        self.dab_error = st.dab_error.clone();
        self.overflows = st.overflow_blocks;
        if !st.dab_remembered.is_empty() && st.dab_remembered != self.s.dab_last_service {
            self.s.dab_last_service = st.dab_remembered.clone();
        }
        // release the lock before the (slower) texture uploads below
        drop(st);
        if retune {
            self.ensure_channel_in_band();
        }
        if self.fm_scan.is_some() {
            self.fm_scan_frames(&frames);
        }
        self.airband_frames(&frames);
        let want_meas = self.tab == SideTab::Measure && self.s.show_side_panel;
        if want_meas {
            let now = self.now();
            for f in &frames {
                self.peak_track.push(now, &f.db, f.center, f.rate);
            }
            if let Some(f) = frames.last() {
                let dc = if self.meas_ignore_dc { 2_000.0 } else { 0.0 };
                if self.meas_hold {
                    // max hold over ~1 s, restarted every second (and when the frame size changes)
                    if self.meas_hold_buf.len() != f.db.len() || now - self.meas_hold_t > 1.0 {
                        if self.meas_hold_buf.len() == f.db.len() {
                            self.meas =
                                crate::measure::analyse(&self.meas_hold_buf, f.center, f.rate, dc);
                        }
                        self.meas_hold_buf = f.db.clone();
                        self.meas_hold_t = now;
                    }
                    for fr in &frames {
                        if fr.db.len() == self.meas_hold_buf.len() {
                            for (h, &v) in self.meas_hold_buf.iter_mut().zip(&fr.db) {
                                *h = h.max(v);
                            }
                        }
                    }
                    if !self.meas.valid {
                        self.meas =
                            crate::measure::analyse(&self.meas_hold_buf, f.center, f.rate, dc);
                    }
                } else {
                    self.meas = crate::measure::analyse(&f.db, f.center, f.rate, dc);
                }
            }
        }
        // no waterfall while hidden: egui would keep every row in memory until the next drawing
        if self.hidden {
            return;
        }
        let d = &self.s.display;
        if self.s.mode == Mode::Sa {
            // analyser frames: calibrated, coloured on the SA amplitude scale
            let (lo, hi) = (self.s.sa.ref_db - 10.0 * self.s.sa.db_div, self.s.sa.ref_db);
            for mut f in frames {
                if cal != 0.0 {
                    f.db.iter_mut().for_each(|v| *v += cal);
                }
                self.view
                    .push_frame(ctx, &f.db, f.center, f.rate, lo, hi, d.colormap, f.complete);
            }
        } else {
            for f in frames {
                self.view.push_frame(
                    ctx, &f.db, f.center, f.rate, d.db_min, d.db_max, d.colormap, f.complete,
                );
            }
        }
    }

    // ------------------------------------------------------------------ tuning

    /// Sets the channel and retunes the source if the channel would leave the received band.
    pub fn set_channel(&mut self, f: u64) {
        match self.s.mode {
            Mode::Dab => return,
            Mode::Wifi => {
                // nearest Wi-Fi channel, in whichever band it falls
                use crate::dsp::wifi::{CHANNELS_5, CHANNELS_24, channel_freq};
                let ch = CHANNELS_24
                    .iter()
                    .chain(CHANNELS_5.iter())
                    .copied()
                    .min_by_key(|&c| channel_freq(c).abs_diff(f))
                    .unwrap_or(6);
                let w = &mut self.s.wireless;
                w.wifi_band5 = ch > 14;
                if w.wifi_band5 {
                    w.wifi_channel5 = ch;
                } else {
                    w.wifi_channel = ch;
                }
                w.wifi_scan = false;
                return;
            }
            Mode::Bt => {
                let ch = &mut self.s.wireless.ble_channel;
                *ch = crate::wireless::bt_channels(*ch)
                    .iter()
                    .copied()
                    .min_by_key(|&c| crate::wireless::bt_freq(c).abs_diff(f))
                    .unwrap_or(37);
                return;
            }
            Mode::Sa => {
                self.s.sa.center = f;
                return;
            }
            Mode::Catv => {
                // selects the channel (nearest QAM carrier if one is close); Lock in the panel
                self.s.catv.lock_freq = self.catv_snap(f);
                return;
            }
            Mode::Adsb | Mode::Ais => return, // always the same frequency
            Mode::Balloon => {
                // the part of the band with this frequency
                if let Some(f) = crate::sonde::PARTS.into_iter().min_by_key(|p| p.abs_diff(f)).filter(|_| self.balloon_in_parts()) {
                    self.set_balloon_part(f);
                }
                return;
            }
            Mode::Ism => {
                self.set_ism_band(f);
                return;
            }
            Mode::Zigbee => {
                // a frequency typed for one of the other bands goes there
                if self.s.source.kind != SourceKind::File && !(2_400_000_000..2_500_000_000).contains(&f) {
                    self.open_ism_band(f);
                } else {
                    self.set_zigbee_channel(crate::zigbee::nearest(f));
                }
                return;
            }
            Mode::Pager => {
                self.s.pager.freq = f;
                self.ensure_channel_in_band();
                return;
            }
            Mode::Slow => {
                self.s.slow.freq = f;
                self.ensure_channel_in_band();
                return;
            }
            _ => {}
        }
        self.s.channel_freq = f;
        if self.s.mode == Mode::Off {
            if self.s.source.kind != SourceKind::File {
                self.s.source.frequency = f;
            }
            return;
        }
        self.ensure_channel_in_band();
    }

    /// CATV needs 20 Msps and its own (low) HackRF gains: remember the current settings, so
    /// leaving the mode puts them back, and switch.
    fn prepare_catv(&mut self) {
        if self.s.source.kind == SourceKind::File {
            return;
        }
        let src = &self.s.source;
        if self.s.catv.restore.is_none() {
            self.s.catv.restore = Some((
                src.sample_rate,
                src.frequency,
                src.hackrf_amp,
                src.hackrf_lna,
                src.hackrf_vga,
            ));
        }
        let c = &self.s.catv;
        self.s.source.sample_rate = crate::catv::RATE;
        self.s.source.hackrf_amp = c.hackrf_amp;
        self.s.source.hackrf_lna = c.hackrf_lna;
        self.s.source.hackrf_vga = c.hackrf_vga;
        if c.lock_freq > 0 {
            self.s.source.frequency = c.lock_freq;
        }
    }

    /// Back from CATV: keep its gains for next time, restore the previous source settings.
    fn leave_catv(&mut self) {
        self.engine.send(Cmd::Catv(crate::catv::Action::Stop));
        let src = &self.s.source;
        self.s.catv.hackrf_amp = src.hackrf_amp;
        self.s.catv.hackrf_lna = src.hackrf_lna;
        self.s.catv.hackrf_vga = src.hackrf_vga;
        if let Some((r, f, amp, lna, vga)) = self.s.catv.restore.take() {
            if self.s.source.kind != SourceKind::File {
                self.s.source.sample_rate = r;
                self.s.source.frequency = f;
            }
            self.s.source.hackrf_amp = amp;
            self.s.source.hackrf_lna = lna;
            self.s.source.hackrf_vga = vga;
        }
    }

    /// ADS-B needs 1090 MHz, at least 2 Msps and its own gains. Like CATV, it remembers what was set.
    fn prepare_adsb(&mut self) {
        let src = &mut self.s.source;
        if src.kind == SourceKind::File {
            return;
        }
        let a = &mut self.s.adsb;
        if a.restore.is_none() {
            a.restore = Some((src.sample_rate, src.frequency, crate::settings::Gains::of(src)));
            a.gains.apply(src);
        }
        // 4 Msps gives the HackRF sharper pulses; the RTL-SDR loses samples above 2.4
        src.sample_rate = if src.kind == SourceKind::HackRf { 4_000_000 } else { 2_400_000 };
        src.frequency = crate::adsb::FREQ;
    }

    fn leave_adsb(&mut self) {
        let restore = self.s.adsb.restore.take();
        if restore.is_some() {
            self.s.adsb.gains = crate::settings::Gains::of(&self.s.source);
        }
        self.restore_source(restore);
    }

    /// AIS needs both channels around 162 MHz, and has its own gains.
    fn prepare_ais(&mut self) {
        let src = &mut self.s.source;
        if src.kind == SourceKind::File {
            return;
        }
        let a = &mut self.s.ais;
        if a.restore.is_none() {
            a.restore = Some((src.sample_rate, src.frequency, crate::settings::Gains::of(src)));
            a.gains.apply(src);
        }
        // the channels are narrow: the lowest rates are enough, and leave the PC in peace
        src.sample_rate = if src.kind == SourceKind::HackRf { 2_000_000 } else { 1_024_000 };
        src.frequency = crate::ais::FREQ;
    }

    fn leave_ais(&mut self) {
        let restore = self.s.ais.restore.take();
        if restore.is_some() {
            self.s.ais.gains = crate::settings::Gains::of(&self.s.source);
        }
        self.restore_source(restore);
    }

    /// ISM needs 2 MHz around the middle of the band, and has its own gains.
    fn prepare_ism(&mut self) {
        let src = &mut self.s.source;
        if src.kind == SourceKind::File {
            // the band is that of the recording; all of it is decoded, so no need for its exact middle
            self.s.ism.freq = crate::ism::preset(src.frequency);
            return;
        }
        let i = &mut self.s.ism;
        if i.restore.is_none() {
            i.restore = Some((src.sample_rate, src.frequency, crate::settings::Gains::of(src)));
            i.gains.apply(src);
        }
        src.sample_rate = if src.kind == SourceKind::HackRf { 4_000_000 } else { 2_400_000 };
        src.frequency = i.freq;
    }

    fn leave_ism(&mut self) {
        let restore = self.s.ism.restore.take();
        if restore.is_some() {
            self.s.ism.gains = crate::settings::Gains::of(&self.s.source);
        }
        self.restore_source(restore);
    }

    pub fn set_ism_band(&mut self, f: u64) {
        let f = f.clamp(1_000_000, 6_000_000_000);
        if f != self.s.ism.freq {
            self.s.ism.freq = f;
            self.ism_selected = None;
            self.prepare_ism();
        }
    }

    /// To this band, also from the Zigbee band.
    pub fn open_ism_band(&mut self, f: u64) {
        if self.s.mode != Mode::Ism {
            self.s.ism.freq = f;
            self.set_mode(Mode::Ism);
        }
        self.set_ism_band(f);
    }

    /// What a mode button does. ISM opens with the band used last, which can be Zigbee.
    pub fn press_mode(&mut self, m: Mode) {
        if m != self.s.mode.button() {
            let zigbee = m == Mode::Ism && self.s.ism.zigbee && crate::zigbee::reaches(self.s.source.kind);
            self.set_mode(if zigbee { Mode::Zigbee } else { m });
        }
    }

    /// Zigbee needs 20 Msps, for four channels at a time, and has its own gains.
    fn prepare_zigbee(&mut self) {
        let src = &mut self.s.source;
        if src.kind == SourceKind::File {
            return;
        }
        let z = &mut self.s.zigbee;
        if z.restore.is_none() {
            z.restore = Some((src.sample_rate, src.frequency, crate::settings::Gains::of(src)));
            z.gains.apply(src);
        }
        // (on other receivers the panel says that a HackRF is needed)
        if src.kind == SourceKind::HackRf {
            src.sample_rate = crate::zigbee::RATE;
        }
        src.frequency = crate::zigbee::tune(z.channel, 0);
    }

    fn leave_zigbee(&mut self) {
        let restore = self.s.zigbee.restore.take();
        if restore.is_some() {
            self.s.zigbee.gains = crate::settings::Gains::of(&self.s.source);
        }
        self.restore_source(restore);
    }

    /// `channel`: 11 to 26, or `zigbee::ALL`
    pub fn set_zigbee_channel(&mut self, channel: u8) {
        if channel != self.s.zigbee.channel {
            self.s.zigbee.channel = channel;
            self.prepare_zigbee();
        }
    }

    /// A receiver that can't take in the whole balloon band at once.
    pub fn balloon_in_parts(&self) -> bool {
        !matches!(self.s.source.kind, SourceKind::File | SourceKind::HackRf)
    }

    /// The balloon band is 6 MHz wide: the HackRF takes in all of it, an RTL-SDR a third at a time.
    fn prepare_balloon(&mut self) {
        let parts = self.balloon_in_parts();
        let src = &mut self.s.source;
        let b = &mut self.s.balloon;
        if src.kind == SourceKind::File {
            b.freq = src.frequency; // all of the recording is searched
            return;
        }
        if b.restore.is_none() {
            b.restore = Some((src.sample_rate, src.frequency, crate::settings::Gains::of(src)));
            b.gains.apply(src);
        }
        if !parts {
            b.freq = crate::sonde::ALL;
        } else if !crate::sonde::PARTS.contains(&b.freq) {
            b.freq = crate::sonde::PARTS[0];
        }
        src.sample_rate = if parts { crate::sonde::RATE_PART } else { crate::sonde::RATE_ALL };
        src.frequency = b.freq;
        self.balloon_since = self.now();
    }

    fn leave_balloon(&mut self) {
        let restore = self.s.balloon.restore.take();
        if restore.is_some() {
            self.s.balloon.gains = crate::settings::Gains::of(&self.s.source);
        }
        self.balloon_selected = None;
        self.restore_source(restore);
    }

    /// Stays in one part of the band.
    pub fn set_balloon_part(&mut self, f: u64) {
        self.s.balloon.freq = f;
        self.s.balloon.search = false;
        self.prepare_balloon();
    }

    /// Called every UI frame: goes on to the next part of the band when nothing is heard in this one.
    fn balloon_step(&mut self) {
        // as long as the slowest balloon needs to be found and read, with some time to settle
        const DWELL_S: f64 = 7.0;
        if self.s.mode != Mode::Balloon || !self.s.balloon.search || !self.running || !self.balloon_in_parts() || self.s.balloon.restore.is_none() {
            return;
        }
        if self.now() - self.balloon_since < DWELL_S {
            return;
        }
        self.balloon_since = self.now();
        let near = self.s.balloon.freq as f64;
        let heard = |b: &crate::sonde::Sonde| (b.freq - near).abs() < crate::sonde::RATE_PART as f64 / 2.0;
        if self.balloon.as_ref().is_some_and(|s| s.sondes.iter().any(|b| heard(b) && s.now - b.last < crate::sonde::LOST_S)) {
            return;
        }
        let parts = crate::sonde::PARTS;
        let i = parts.iter().position(|p| *p == self.s.balloon.freq).map_or(0, |i| (i + 1) % parts.len());
        self.s.balloon.freq = parts[i];
        self.prepare_balloon();
    }

    /// Puts back what was set before a mode with its own tuning and gains.
    fn restore_source(&mut self, before: Option<(u32, u64, crate::settings::Gains)>) {
        let src = &mut self.s.source;
        if let Some((rate, freq, gains)) = before {
            gains.apply(src);
            if src.kind != SourceKind::File {
                // the source may have been changed meanwhile, and not every rate suits every one
                src.sample_rate = if src.kind.sample_rates().contains(&rate) { rate } else { src.kind.default_rate() };
                src.frequency = freq;
            }
        }
    }

    /// A frequency clicked in CATV mode → the centre of the carrier it falls in, if any.
    pub fn catv_snap(&self, f: u64) -> u64 {
        if let Some(c) = &self.catv {
            let ff = f as f64;
            if let Some(k) = c.carriers.iter().find(|k| ff >= k.lo - 0.5e6 && ff <= k.hi + 0.5e6) {
                return k.tune_freq();
            }
        }
        f
    }

    pub fn ensure_channel_in_band(&mut self) {
        if self.s.source.kind == SourceKind::File
            || matches!(self.s.mode, Mode::Off | Mode::Sa | Mode::Wifi | Mode::Bt | Mode::Catv | Mode::Adsb | Mode::Ais | Mode::Ism | Mode::Zigbee | Mode::Balloon)
        {
            return;
        }
        let rate = self.s.source.sample_rate as f64;
        let ch = self.channel_freq() as f64;
        let center = self.s.source.frequency as f64;
        let (lo, hi) = self.s.mode.passband(self.s.width(self.s.mode));
        let margin = rate * 0.45;
        if self.s.mode == Mode::Slow {
            // beside the receiver's own carrier in the middle, which is stronger than many a slow signal
            let near = (ch - center).abs();
            if near < (rate / 16.0).min(5_000.0) || near + hi > margin {
                let nf = if ch > rate / 4.0 { ch - rate / 4.0 } else { ch + rate / 4.0 };
                self.s.source.frequency = ((nf / 1000.0).round() * 1000.0) as u64;
            }
            return;
        }
        if self.s.source.kind == SourceKind::Kiwi {
            // so narrow that the channel gets the middle
            if ch + lo < center - margin || ch + hi > center + margin {
                self.s.source.frequency = (ch + (lo + hi) / 2.0).max(0.0) as u64;
            }
            return;
        }
        if ch + lo < center - margin || ch + hi > center + margin {
            // put the channel a quarter of the band away from the centre (off the DC spike)
            let nf = (ch - rate / 4.0).max(0.0);
            self.s.source.frequency = ((nf / 1000.0).round() * 1000.0) as u64;
        }
    }

    pub fn step_channel(&mut self, n: i32) {
        match self.s.mode {
            Mode::Wifi => {
                let w = &mut self.s.wireless;
                let list = crate::dsp::wifi::band_channels(w.wifi_band5);
                let cur = if w.wifi_band5 {
                    w.wifi_channel5
                } else {
                    w.wifi_channel
                };
                let i = list.iter().position(|&c| c == cur).unwrap_or(0) as i32;
                let c = list[(i + n).clamp(0, list.len() as i32 - 1) as usize];
                if w.wifi_band5 {
                    w.wifi_channel5 = c;
                } else {
                    w.wifi_channel = c;
                }
                w.wifi_scan = false;
                return;
            }
            Mode::Bt => {
                let w = &mut self.s.wireless;
                let list = crate::wireless::bt_channels(w.ble_channel);
                let i = list.iter().position(|&c| c == w.ble_channel).unwrap_or(0) as i32;
                w.ble_channel = list[(i + n).rem_euclid(list.len() as i32) as usize];
                return;
            }
            Mode::Sa => {
                // a tenth of the span per notch (or the tuning step in zero span)
                let st = if self.s.sa.span > 0 {
                    (self.s.sa.span / 10).max(1) as i64
                } else {
                    self.s.step(Mode::Sa) as i64
                };
                self.s.sa.center = (self.s.sa.center as i64 + n as i64 * st).max(0) as u64;
                return;
            }
            _ => {}
        }
        if self.s.mode == Mode::Ism {
            let bands: Vec<_> = crate::ism::BANDS.into_iter().filter(|b| crate::ism::reaches(self.s.source.kind, b.1)).collect();
            let i = bands.iter().position(|b| b.1 == self.s.ism.freq).unwrap_or(0) as i32;
            self.set_ism_band(bands[(i + n).rem_euclid(bands.len() as i32) as usize].1);
            return;
        }
        if self.s.mode == Mode::Zigbee {
            let c = match self.s.zigbee.channel {
                crate::zigbee::ALL => if n > 0 { 11 } else { 26 },
                c => (c as i32 + n).clamp(11, 26) as u8,
            };
            self.set_zigbee_channel(c);
            return;
        }
        if self.s.mode == Mode::Balloon {
            if self.balloon_in_parts() {
                let parts = crate::sonde::PARTS;
                let i = parts.iter().position(|p| *p == self.s.balloon.freq).unwrap_or(0) as i32;
                self.set_balloon_part(parts[(i + n).rem_euclid(parts.len() as i32) as usize]);
            }
            return;
        }
        if self.s.mode == Mode::Dab {
            // channel by channel through Band III
            let list = &model::BAND_III;
            let i = list
                .iter()
                .position(|c| c.name == self.s.dab_channel)
                .unwrap_or(0) as i32;
            let j = (i + n).clamp(0, list.len() as i32 - 1) as usize;
            self.set_dab_channel(list[j].name.to_string());
            return;
        }
        // snap to the step grid, then move n steps (integer division truncates down)
        let step = self.s.step(self.s.mode) as i64;
        let now = match self.s.mode {
            Mode::Pager => self.s.pager.freq,
            Mode::Slow => self.s.slow.freq,
            _ => self.s.channel_freq,
        };
        let f = (now as i64 / step + n as i64) * step;
        self.set_channel(f.max(0) as u64);
    }

    pub fn set_mode(&mut self, m: Mode) {
        if m == self.s.mode {
            return;
        }
        if self.s.source.kind == SourceKind::Kiwi && !m.narrow() {
            self.toast(format!("{} needs more bandwidth than a web receiver sends. Choose another source.", m.name()));
            return;
        }
        let was_sa = self.s.mode == Mode::Sa;
        let old_low = self.s.source.low_latency;
        if m == Mode::Sa {
            // start the analyser on what was being looked at
            let f = self.channel_freq();
            if f > 0 {
                self.s.sa.center = f;
            }
            if self.s.sa.span == 0 && self.s.sa.center == 0 {
                self.s.sa.span = 1_000_000;
            }
            self.s.source.low_latency = true;
            self.sa_info = None;
            self.sa_time = None;
            self.last_sa = None;
            self.view.clear_traces();
        } else if was_sa {
            // leave the source and the channel where the analyser was looking
            self.s.channel_freq = self.s.sa.center;
            if self.s.source.kind != SourceKind::File {
                self.s.source.frequency = self.s.sa.center;
            }
            self.s.source.low_latency = false;
            if let Some(r) = self.rate_before_sa.take() {
                if self.s.source.kind != SourceKind::File {
                    self.s.source.sample_rate = r;
                }
            }
            self.last_src = None;
        }
        self.set_mode_inner(m);
        // the RTL-SDR's USB transfer size is fixed while streaming: restart for the new one
        if self.running
            && self.s.source.low_latency != old_low
            && self.s.source.kind == SourceKind::RtlSdr
        {
            self.start();
        }
    }

    fn set_mode_inner(&mut self, m: Mode) {
        let was_dab = self.s.mode == Mode::Dab;
        let was_wireless = matches!(self.s.mode, Mode::Wifi | Mode::Bt);
        let was_catv = self.s.mode == Mode::Catv;
        let was_adsb = self.s.mode == Mode::Adsb;
        let was_ais = self.s.mode == Mode::Ais;
        let was_ism = self.s.mode == Mode::Ism;
        let was_zigbee = self.s.mode == Mode::Zigbee;
        let was_balloon = self.s.mode == Mode::Balloon;
        self.s.mode = m;
        if was_ism || was_zigbee {
            self.s.ism.zigbee = was_zigbee;
        }
        if was_catv {
            self.leave_catv();
        }
        if was_adsb {
            self.leave_adsb();
        }
        if was_ais {
            self.leave_ais();
        }
        if was_ism {
            self.leave_ism();
        }
        if was_zigbee {
            self.leave_zigbee();
        }
        if was_balloon {
            self.leave_balloon();
        }
        if matches!(m, Mode::Catv | Mode::Adsb | Mode::Ais | Mode::Ism | Mode::Zigbee | Mode::Balloon) {
            if was_wireless {
                if let Some((r, f)) = self.before_wireless.take() {
                    self.s.source.sample_rate = r;
                    self.s.source.frequency = f;
                }
            }
            if was_dab {
                if let Some(r) = self.rate_before_dab.take() {
                    self.s.source.sample_rate = r;
                }
                self.scan = None;
                self.scan_state.running = false;
            }
            match m {
                Mode::Catv => self.prepare_catv(),
                Mode::Adsb => self.prepare_adsb(),
                Mode::Ais => self.prepare_ais(),
                Mode::Zigbee => self.prepare_zigbee(),
                Mode::Balloon => self.prepare_balloon(),
                _ => self.prepare_ism(),
            }
            self.view.reset_zoom();
            return;
        }
        if matches!(m, Mode::Wifi | Mode::Bt) {
            if was_dab {
                if let Some(r) = self.rate_before_dab.take() {
                    self.s.source.sample_rate = r;
                }
            }
            self.wifi = None;
            self.ble = None;
            self.last_wireless = None;
            self.prepare_wireless_tuning();
            self.view.reset_zoom();
            return;
        }
        if was_wireless {
            if let Some((r, f)) = self.before_wireless.take() {
                self.s.source.sample_rate = r;
                self.s.source.frequency = f;
            } else if self.s.source.kind != SourceKind::File
                && self.s.source.sample_rate == crate::wireless::RATE
            {
                // started in WIFI/BT (nothing saved to go back to): 20 Msps would overload the
                // other modes
                self.s.source.sample_rate = 2_048_000;
            }
        }
        if m == Mode::Dab {
            self.prepare_dab_tuning();
        } else {
            if was_dab {
                if let Some(r) = self.rate_before_dab.take() {
                    self.s.source.sample_rate = r;
                }
                self.scan = None;
                self.scan_state.running = false;
            }
            self.ensure_channel_in_band();
        }
        self.view.reset_zoom();
    }

    fn prepare_dab_tuning(&mut self) {
        if self.s.source.kind == SourceKind::File {
            return;
        }
        if self.s.source.sample_rate != 2_048_000 {
            if self.rate_before_dab.is_none() {
                self.rate_before_dab = Some(self.s.source.sample_rate);
            }
            self.s.source.sample_rate = 2_048_000;
        }
        self.s.source.frequency = self.channel_freq();
    }

    pub fn set_dab_channel(&mut self, name: String) {
        self.s.dab_channel = name;
        self.prepare_dab_tuning();
    }

    pub fn dab_select(&mut self, sid: u32) {
        self.engine.send(Cmd::DabSelect(sid));
    }

    // ------------------------------------------------------------------ DAB scan

    pub fn start_scan(&mut self) {
        if !self.running {
            self.start();
        }
        scan_log_line(&format!(
            "=== scan start: source {:?}, rate {}, lna {}, vga {}, amp {}, rtl gain {}, agc {}, dwell {:.1} s",
            self.s.source.kind,
            self.s.source.sample_rate,
            self.s.source.hackrf_lna,
            self.s.source.hackrf_vga,
            self.s.source.hackrf_amp,
            self.s.source.rtl_gain,
            self.s.source.rtl_agc,
            self.s.dab_scan_dwell_s.clamp(2.0, 20.0)
        ));
        let channels = model::scan_list();
        self.scan_state = DabScanState {
            running: true,
            count: channels.len(),
            ..Default::default()
        };
        let first = channels[0].name.to_string();
        let retune = self.needs_retune(channels[0].freq);
        self.scan = Some(Scan {
            channels,
            index: 0,
            phase: ScanPhase::Tuning,
            t0: self.now(),
            previous_channel: self.s.dab_channel.clone(),
            retune,
        });
        self.set_dab_channel(first);
    }

    fn auto_scan_step(&mut self) {
        if self.auto_scans == 0 || self.scan.is_some() || self.now() < self.auto_next_at {
            return;
        }
        if self.scan_state.finished && self.auto_lna_step != 0 {
            let lna = (self.s.source.hackrf_lna as i32 + self.auto_lna_step).clamp(0, 40) as u32;
            self.s.source.hackrf_lna = lna;
            scan_log_line(&format!("auto: LNA set to {lna}"));
        }
        self.auto_scans -= 1;
        self.start_scan();
        self.auto_next_at = 0.0;
    }

    /// Whether tuning to `freq` will give the DAB receiver a fresh start (it only restarts when the
    /// channel moves by more than 100 kHz).
    fn needs_retune(&self, freq: u64) -> bool {
        match &self.dab {
            Some(d) if d.active => d.frequency.abs_diff(freq) > 100_000,
            _ => true,
        }
    }

    pub fn stop_scan(&mut self) {
        self.scan = None;
        self.scan_state.running = false;
        if self.scan_state.found.is_empty() {
            self.scan_state.found = self.s.dab_ensembles.clone();
        }
    }

    /// Advances the DAB scan (once per frame). Reads the latest DAB state snapshot, moves
    /// through the phases with timeouts, logs a line per channel and saves found ensembles.
    fn scan_step(&mut self) {
        let dwell = self.s.dab_scan_dwell_s.clamp(2.0, 20.0) as f64;
        let Some(scan) = self.scan.as_mut() else {
            return;
        };
        let now = self.start_time.elapsed().as_secs_f64();
        let ch = scan.channels[scan.index];
        let el = now - scan.t0;
        let st = self.dab.clone().unwrap_or_default();
        let on_channel = st.active && st.frequency.abs_diff(ch.freq) < 1000;
        let mut next = false;
        let mut note: Option<String> = None;
        match scan.phase {
            ScanPhase::Tuning => {
                // tuned since this step began (the age is only refreshed every 0.5 s)
                if on_channel && (!scan.retune || (st.seconds_since_tune as f64) < el + 0.6) {
                    scan.phase = ScanPhase::WaitSync;
                    scan.t0 = now;
                } else if el > 4.0 {
                    note = Some(format!("{}: not tuned (is the source running?)", ch.name));
                    next = true;
                }
            }
            ScanPhase::WaitSync => {
                if st.sync_seen {
                    scan.phase = ScanPhase::WaitInfo;
                    scan.t0 = now;
                } else if el > dwell {
                    note = Some(format!("{}: no signal", ch.name));
                    next = true;
                }
            }
            ScanPhase::WaitInfo => {
                if !st.ensemble_label.is_empty() && !st.services.is_empty() {
                    scan.phase = ScanPhase::Collect;
                    scan.t0 = now;
                } else if el > 10.0 {
                    note = Some(format!(
                        "{}: DAB signal but no ensemble info (SNR {} dB, FIC {}%)",
                        ch.name, st.snr, st.quality.fic
                    ));
                    next = true;
                }
            }
            ScanPhase::Collect => {
                if el > 2.5 {
                    let label = if st.ensemble_label.is_empty() {
                        "(unnamed)".to_string()
                    } else {
                        st.ensemble_label.clone()
                    };
                    self.scan_state.found.push(SavedEnsemble {
                        channel: ch.name.to_string(),
                        frequency: ch.freq,
                        label: label.clone(),
                        ensemble_id: st.ensemble_id,
                        services: st.services.iter().map(|s| s.label.clone()).collect(),
                        missed: false,
                    });
                    note = Some(format!(
                        "{}: {}, {} services (SNR {} dB)",
                        ch.name,
                        label,
                        st.services.len(),
                        st.snr
                    ));
                    next = true;
                }
            }
        }
        if let Some(n) = note {
            let diag = format!(
                "  [t {:.1}s, in {:.2} Msps, level {:.1} dB, dropped {}, overflows {}, since tune {:.1}s, sync {}]",
                now,
                st.input_rate as f64 / 1e6,
                st.input_level_db,
                st.dropped_samples,
                self.overflows,
                st.seconds_since_tune,
                st.sync_seen
            );
            scan_log_line(&format!("{n}{diag}"));
            self.scan_state.log.push(n);
        }
        // `scan` (a &mut into self.scan) can't be held across the self.* calls above, so it is
        // borrowed again here
        if next {
            let scan = self.scan.as_mut().unwrap();
            scan.index += 1;
            if scan.index >= scan.channels.len() {
                let found = self.scan_state.found.clone();
                self.scan = None;
                self.scan_state.running = false;
                self.scan_state.finished = true;
                scan_log_line(&format!("=== scan finished: {} ensembles", found.len()));
                if self.auto_scans > 0 {
                    self.auto_next_at = now + 20.0;
                } else if self.auto_quit {
                    self.auto_next_at = -1.0;
                }
                if !found.is_empty() {
                    self.s.dab_ensembles = model::merge_scan(&self.s.dab_ensembles, &found);
                    self.set_dab_channel(found[0].channel.clone());
                    let kept = self.s.dab_ensembles.len() - found.len();
                    self.toast(if kept == 0 {
                        format!("Scan finished: {} ensembles found", found.len())
                    } else {
                        format!(
                            "Scan finished: {} ensembles found, {kept} kept from earlier scans",
                            found.len()
                        )
                    });
                } else {
                    self.scan_state.found = self.s.dab_ensembles.clone();
                    self.toast("Scan finished: nothing found. Check the antenna and gain.");
                }
            } else {
                let f = scan.channels[scan.index].freq;
                let retune = self.needs_retune(f);
                let scan = self.scan.as_mut().unwrap();
                scan.retune = retune;
                scan.phase = ScanPhase::Tuning;
                scan.t0 = now;
                let name = scan.channels[scan.index].name.to_string();
                self.scan_state.index = scan.index;
                self.scan_state.current = name.clone();
                self.set_dab_channel(name);
            }
        } else {
            self.scan_state.current = ch.name.to_string();
            self.scan_state.index = scan.index;
        }
    }

    // ------------------------------------------------------------------ recording

    pub fn start_recording(&mut self) {
        if !self.running {
            self.toast("Start the source first.");
            return;
        }
        if self.s.mode == Mode::Sa {
            self.toast("The spectrum analyzer can't record. Choose another mode first.");
            return;
        }
        let dir = if self.s.record_dir.is_empty() {
            crate::folders::default_recordings_dir()
        } else {
            std::path::PathBuf::from(&self.s.record_dir)
        };
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.toast(format!("Could not create {}: {e}", dir.display()));
            return;
        }
        let fmt = match self.s.source.kind {
            SourceKind::HackRf => crate::settings::FileFormat::Cs8,
            SourceKind::File => self.s.source.file_format,
            _ => crate::settings::FileFormat::Cu8,
        };
        let name = format!(
            "RFA_{}_{}Hz_{}sps.{}",
            chrono::Local::now().format("%Y%m%d_%H%M%S"),
            self.s.source.frequency,
            self.s.source.sample_rate,
            fmt.ext()
        );
        let path = dir.join(name).to_string_lossy().into_owned();
        self.engine.send(Cmd::StartRecording {
            path,
            only_squelch: self.s.record_only_squelch,
            stop_bytes: self.s.record_stop_mb as u64 * 1_000_000,
            stop_secs: self.s.record_stop_sec as u64,
        });
    }

    pub fn stop_recording(&mut self) {
        self.engine.send(Cmd::StopRecording);
    }

    // ------------------------------------------------------------------ UI

    fn apply_look(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        // egui's own Ctrl + and Ctrl - would be undone here: change the setting instead
        ctx.options_mut(|o| o.zoom_with_keyboard = false);
        let d = &mut self.s.display;
        let (bigger, smaller, reset) = ctx.input_mut(|i| {
            use egui::gui_zoom::kb_shortcuts as k;
            (
                i.consume_shortcut(&k::ZOOM_IN) || i.consume_shortcut(&k::ZOOM_IN_SECONDARY),
                i.consume_shortcut(&k::ZOOM_OUT),
                i.consume_shortcut(&k::ZOOM_RESET),
            )
        });
        // from the size on the screen, which may be less than the setting
        let now = ctx.zoom_factor();
        if bigger || smaller {
            let step = if bigger { 0.1 } else { -0.1 };
            d.ui_scale = ((now + step) * 20.0).round().clamp(16.0, 50.0) / 20.0;
        } else if reset {
            d.ui_scale = crate::settings::DisplayConfig::default().ui_scale;
        }
        let window = ctx.content_rect().size() * now;
        // (minimized: 0x0)
        if window.x > 100.0 && window.y > 100.0 {
            let scale = if d.fit_window { crate::ui::layout::fitting_scale(d.ui_scale, window) } else { d.ui_scale };
            if (scale - now).abs() > 0.001 {
                ctx.set_zoom_factor(scale);
            }
        }
        if self.applied_dark != Some(self.s.display.dark) {
            ctx.set_theme(if self.s.display.dark {
                egui::Theme::Dark
            } else {
                egui::Theme::Light
            });
            self.applied_dark = Some(self.s.display.dark);
            self.title_bar_set = None;
        }
        // Repeated every second: winit goes back to the Windows theme on any system settings change
        if self.title_bar_set.is_none_or(|t| t.elapsed().as_secs() >= 1) {
            if let Some(w) = frame.winit_window() {
                crate::window::color_title_bar(w, self.s.display.dark);
            }
            self.title_bar_set = Some(std::time::Instant::now());
        }
    }

    fn shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.egui_wants_keyboard_input() {
            return;
        }
        let (f5, left, right, pgup, pgdn, m, space) = ctx.input(|i| {
            (
                i.key_pressed(egui::Key::F5),
                i.key_pressed(egui::Key::ArrowLeft),
                i.key_pressed(egui::Key::ArrowRight),
                i.key_pressed(egui::Key::PageUp),
                i.key_pressed(egui::Key::PageDown),
                i.key_pressed(egui::Key::M),
                i.key_pressed(egui::Key::Space),
            )
        });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.enlarged = Default::default();
        }
        if f5 || space {
            self.toggle_run();
        }
        for (pressed, by) in [(left, -1), (right, 1)] {
            if pressed && self.microscope.open {
                self.microscope.go(by);
            } else if pressed {
                self.step_channel(by);
            }
        }
        if pgup {
            self.step_channel(10);
        }
        if pgdn {
            self.step_channel(-10);
        }
        if m {
            self.s.muted = !self.s.muted;
        }
    }

    fn top_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            let (label, col) = if self.running { ("■  Stop", Color32::from_rgb(190, 50, 50)) } else { ("▶  Start", Color32::from_rgb(40, 140, 70)) };
            if ui.add(egui::Button::new(RichText::new(label).size(16.0).color(Color32::WHITE)).fill(col).min_size(egui::vec2(96.0, 36.0))).clicked() {
                self.toggle_run();
            }
            // a narrow window: a smaller frequency, and the source only in the status bar
            let compact = ui.available_width() < 1180.0;
            // (a half screen on a small laptop: without the box to type a frequency, too)
            let tiny = ui.available_width() < 800.0;
            if !compact { ui.vertical(|ui| {
                ui.label(RichText::new(self.s.source.kind.name()).strong());
                let info = if self.running && self.sample_rate > 0 { format!("{:.3} Msps", self.sample_rate as f64 / 1e6) } else { "stopped".into() };
                ui.label(RichText::new(info).weak());
            }); }
            ui.separator();
            // channel frequency
            let freq = self.channel_freq();
            let editable = !matches!(self.s.mode, Mode::Dab | Mode::Adsb | Mode::Ais | Mode::Balloon);
            if let Some(nf) = frequency_display(ui, "chan", freq, if compact { 26.0 } else { 32.0 }, editable) {
                if self.s.mode == Mode::Off {
                    self.s.channel_freq = nf;
                    self.s.source.frequency = nf;
                } else {
                    self.set_channel(nf);
                }
            }
            if !tiny { ui.label(RichText::new("Hz").weak()); }
            if !tiny { ui.vertical(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.freq_input).hint_text("Go to…").desired_width(80.0));
                if r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    if let Some(f) = parse_frequency(&self.freq_input) {
                        if self.s.mode == Mode::Dab {
                            if let Some(c) = model::channel_for_freq(f) {
                                self.set_dab_channel(c.name.to_string());
                            }
                        } else if self.s.mode == Mode::Off {
                            self.s.channel_freq = f;
                            self.s.source.frequency = f;
                        } else {
                            self.set_channel(f);
                        }
                        self.freq_input.clear();
                    }
                }
                if self.s.mode == Mode::Dab {
                    let ch = model::channel_by_name(&self.s.dab_channel);
                    ui.label(RichText::new(format!("DAB channel {}", ch.map(|c| c.name).unwrap_or("-"))).weak());
                } else {
                    ui.label(RichText::new(format!("Step {}", fmt_hz(self.s.step(self.s.mode) as f64))).weak());
                }
            }); }
            ui.separator();
            // modes: compact buttons; the status line below is clipped to the button row's width
            // so a long description never widens the bar
            // (in a narrow window: more rows of buttons instead, or the level meter and the menu on
            // the right would fall off)
            let right = if self.recording.is_some() { 365.0 } else { 295.0 };
            let rows = mode_rows(ui, ui.available_width() - right);
            ui.vertical(|ui| {
                let mut row = 0.0;
                for modes in &rows {
                    row = self.mode_buttons(ui, modes);
                }
                if rows.len() > 1 {
                    return;
                }
                ui.set_max_width(row);
                // status line under the modes
                let txt = match self.s.mode {
                    Mode::Wfm => {
                        let mut t = if self.fm.stereo { "STEREO".to_string() } else if self.fm.pilot_locked { "pilot (stereo off)".into() } else { "MONO".into() };
                        if let Some(r) = &self.rds {
                            t += &format!("   RDS {}   {}", r.ps.trim(), r.pi.map(|p| format!("PI {p:04X}")).unwrap_or_default());
                        }
                        t
                    }
                    Mode::Dab => self
                        .dab
                        .as_ref()
                        .map(|d| {
                            let svc = d.selected().map(|s| s.label.clone()).unwrap_or_default();
                            format!("{}  {}  {}", if d.sync { "SYNC" } else { "no sync" }, d.ensemble_label, svc)
                        })
                        .unwrap_or_else(|| "DAB+ (start the source)".into()),
                    _ => self.s.mode.description().to_string(),
                };
                ui.add(egui::Label::new(RichText::new(txt).weak()).truncate());
            });
            ui.separator();
            // level meter
            ui.vertical(|ui| {
                let lvl = if matches!(self.s.mode, Mode::Off | Mode::Sa) { self.input_db } else { self.channel_db };
                let frac = ((lvl + 100.0) / 80.0).clamp(0.0, 1.0);
                let col = if self.s.squelch_enabled && !self.squelch_open { Color32::from_rgb(120, 120, 120) } else { Color32::from_rgb(60, 180, 90) };
                ui.add(egui::ProgressBar::new(frac).desired_width(96.0).fill(col).text(format!("{lvl:.1} dB")));
                ui.horizontal(|ui| {
                    ui.spacing_mut().slider_width = 64.0;
                    let mute = if self.s.muted { "🔇" } else { "🔊" };
                    if ui.button(mute).on_hover_text("Mute (M)").clicked() {
                        self.s.muted = !self.s.muted;
                    }
                    ui.add(egui::Slider::new(&mut self.s.volume, 0.0..=1.5).show_value(false)).on_hover_text("Volume");
                });
            });
            ui.separator();
            let rec = self.recording.is_some();
            let rec_label = if rec { RichText::new("⏺ Rec").color(Color32::from_rgb(230, 60, 60)) } else { RichText::new("⏺ Rec") };
            if ui.add(egui::Button::new(rec_label.size(14.0)).min_size(egui::vec2(0.0, 30.0))).on_hover_text("Record IQ or audio (see the Recording tab)").clicked() {
                if rec { self.stop_recording() } else { self.start_recording() }
            }
            if ui
                .add(egui::Button::new(RichText::new("❄").size(14.0)).min_size(egui::vec2(0.0, 30.0)))
                .on_hover_text("Freeze: opens the last moments of the signal in the Microscope, step by step. Reception goes on.")
                .clicked()
            {
                self.freeze();
            }
            if let Some(r) = &self.recording {
                ui.label(format!("{:.1} MB\n{:.0} s", r.bytes as f64 / 1e6, r.seconds));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.menu_button(RichText::new("⚙").size(20.0), |ui| {
                    ui.checkbox(&mut self.s.show_side_panel, "Settings panel");
                    ui.checkbox(&mut self.s.show_info_panel, "Info panel (RDS / DAB)");
                    ui.checkbox(&mut self.s.display.dark, "Dark theme");
                    ui.add(egui::Slider::new(&mut self.s.display.ui_scale, 0.8..=2.5).text("UI scale"));
                    ui.checkbox(&mut self.s.display.fit_window, "Smaller in a small window");
                    ui.separator();
                    if ui.button("FM stations (scan and presets)").clicked() {
                        self.show_fm_window = true;
                    }
                    if ui.button("Airband (air stations around you)").clicked() {
                        self.show_airband = true;
                    }
                    if ui
                        .button("Microscope (inside a signal)")
                        .on_hover_text("Shows step by step how the app decodes a signal. Has examples that work without a radio.")
                        .clicked()
                    {
                        self.microscope.show(self.s.mode);
                    }
                    if ui.button("User guide").on_hover_text("Opens the guide on GitHub in the browser").clicked() {
                        ui.ctx().open_url(egui::OpenUrl::new_tab(crate::ui::GUIDE_URL));
                    }
                    if ui.button("Keyboard and mouse help").clicked() {
                        self.show_help = true;
                    }
                    if ui.button("About").clicked() {
                        self.show_about = true;
                    }
                });
            });
        });
    }

    /// One row of mode buttons; returns its width.
    fn mode_buttons(&mut self, ui: &mut egui::Ui, modes: &[Mode]) -> f32 {
        let row = ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            ui.spacing_mut().button_padding = egui::vec2(5.0, 2.0);
            // WIFI and BT need 20 Msps at 2.4 GHz: the HackRF (or a recording made with one)
            let wideband = matches!(self.s.source.kind, SourceKind::HackRf | SourceKind::File);
            // (CATV too: 8 MHz channels need 20 Msps)
            for &m in modes {
                let sel = self.s.mode.button() == m;
                let b = egui::Button::selectable(sel, RichText::new(m.name()).size(12.5).strong()).min_size(egui::vec2(0.0, 22.0));
                let web = self.s.source.kind == SourceKind::Kiwi && !m.narrow();
                let ok = !web && (wideband || !matches!(m, Mode::Wifi | Mode::Bt | Mode::Catv)) || sel;
                let needs = if web { "More bandwidth than a web receiver sends: choose another source" } else { "Needs the HackRF (2.4 GHz at 20 Msps): choose it on the Source tab" };
                let r = ui.add_enabled(ok, b).on_hover_text(m.description()).on_disabled_hover_text(format!("{}. {needs}.", m.description()));
                if r.clicked() {
                    self.press_mode(m);
                }
            }
        });
        row.response.rect.width()
    }

    fn status_bar(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if let Some(e) = &self.error {
                ui.label(RichText::new(format!("⚠ {e}")).color(Color32::from_rgb(230, 90, 80)));
                if ui.small_button("✕").clicked() {
                    self.error = None;
                }
                ui.separator();
            }
            if self.running {
                ui.label(&self.description);
                ui.separator();
                ui.label(format!("centre {:.4} MHz", self.view.center / 1e6));
                ui.separator();
                ui.label(format!("CPU {:.0}%", self.load * 100.0));
                if self.overflows > 0 {
                    ui.label(
                        RichText::new(format!("{} overflows", self.overflows))
                            .color(Color32::from_rgb(230, 160, 60)),
                    );
                }
            } else {
                ui.label("Stopped");
            }
            // before the audio device, whose name is cut off if there is no room
            if let Some((msg, until)) = self.toast.clone() {
                if self.now() < until {
                    ui.separator();
                    ui.label(RichText::new(msg).color(Color32::from_rgb(120, 200, 255)));
                } else {
                    self.toast = None;
                }
            }
            ui.separator();
            match (&self.audio_out, &self.audio_error) {
                (Some(a), _) => {
                    let t = format!("Audio: {} ({} Hz)", a.device_name, a.device_rate);
                    ui.add(egui::Label::new(t).truncate());
                }
                (None, Some(e)) => {
                    let t = RichText::new(format!("Audio: {e}")).color(Color32::from_rgb(230, 90, 80));
                    ui.add(egui::Label::new(t).truncate());
                }
                _ => {}
            }
        });
    }

    pub fn spectrum_area(&mut self, ui: &mut egui::Ui) {
        let dab_label = if self.s.mode == Mode::Dab {
            self.dab
                .as_ref()
                .map(|d| format!("{} {}", self.s.dab_channel, d.ensemble_label))
                .or(Some(self.s.dab_channel.clone()))
        } else {
            None
        };
        let sa = (self.s.mode == Mode::Sa).then(|| self.sa_view());
        let (db_min, db_max) = if self.s.mode == Mode::Sa {
            (self.s.sa.ref_db - 10.0 * self.s.sa.db_div, self.s.sa.ref_db)
        } else {
            (self.s.display.db_min, self.s.display.db_max)
        };
        let p = ViewParams {
            db_min,
            db_max,
            channel: self.channel_freq(),
            mode: self.s.mode,
            width: self.s.width(self.s.mode),
            step: self.s.step(self.s.mode),
            fill: self.s.display.fill_spectrum,
            peak_hold: self.s.display.peak_hold,
            split: self.s.display.split,
            squelch_db: None,
            dab_label,
            labels: if self.s.mode == Mode::Balloon { self.balloon_labels() } else { self.airband_labels() },
            sa,
        };
        for a in self.view.show(ui, &p) {
            match a {
                // a click in the spectrum would move the band a little, and empty the table
                Action::SetChannel(_) if self.s.mode == Mode::Ism => {}
                // a click on a balloon's name or signal shows that balloon
                Action::SetChannel(f) if self.s.mode == Mode::Balloon => self.pick_balloon(f),
                Action::SetChannel(f) => self.set_channel(f),
                Action::StepChannel(n) => self.step_channel(n),
                Action::TuneSource(df) => {
                    if self.s.source.kind != SourceKind::File
                            && !matches!(self.s.mode, Mode::Dab | Mode::Sa | Mode::Adsb | Mode::Ais | Mode::Ism | Mode::Zigbee | Mode::Balloon)
                    {
                        let nf = (self.s.source.frequency as f64 + df).max(0.0);
                        self.s.source.frequency = nf as u64;
                        if self.s.mode == Mode::Off {
                            self.s.channel_freq = nf as u64;
                        }
                    }
                }
                Action::SetDbRange(lo, hi) => {
                    if self.s.mode == Mode::Sa {
                        self.s.sa.ref_db = hi.clamp(-200.0, 60.0);
                        self.s.sa.db_div = ((hi - lo) / 10.0).clamp(0.5, 30.0);
                    } else {
                        self.s.display.db_min = lo.clamp(-200.0, 50.0);
                        self.s.display.db_max = hi.clamp(lo + 5.0, 60.0);
                    }
                }
                Action::SaCenter(f) => self.s.sa.center = f.round().max(0.0) as u64,
                Action::SaSpan(c, sp) => {
                    self.s.sa.center = c.round().max(0.0) as u64;
                    self.s.sa.span = sp.round().max(100.0) as u64;
                }
                Action::Marker(k, f) => {
                    let m = &mut self.s.sa.markers[k.min(3)];
                    m.on = true;
                    m.track = false;
                    m.freq = f;
                    self.s.sa.active_marker = k.min(3);
                }
            }
        }
    }

    /// Sets the dB range from the latest spectrum: 20th percentile (noise) − 10 dB to the
    /// 99.9th percentile (peaks, ignoring a few outlier bins) + 10 dB.
    /// What the spectrum view draws for SA mode.
    fn sa_view(&mut self) -> crate::ui::spectrum::SaView {
        self.sa_update();
        let c = &self.s.sa;
        let markers = (0..4)
            .filter(|&k| c.markers[k].on)
            .map(|k| (k, c.markers[k].freq, k == c.active_marker))
            .collect();
        let mut bands = Vec::new();
        if let Some((_, _, b)) = self.sa_channel_power() {
            for (i, (a, z)) in b.into_iter().enumerate() {
                let col = if i == 0 {
                    Color32::from_rgba_unmultiplied(90, 200, 120, 40)
                } else {
                    Color32::from_rgba_unmultiplied(230, 180, 70, 30)
                };
                bands.push((a, z, col));
            }
        }
        let limit_line = self.sa_limit().map(|l| l.0).unwrap_or_default();
        let c = &self.s.sa;
        crate::ui::spectrum::SaView {
            detector: c.detector,
            markers,
            active_marker: c.active_marker,
            limit: limit_line,
            db_div: c.db_div,
            unit: self.sa_unit(),
            bands,
            zero_span: if c.span == 0 {
                self.sa_time.clone()
            } else {
                None
            },
            zs_trigger: (c.span == 0 && c.zs_trigger).then_some(c.zs_trig_db),
            center: c.center as f64,
            span: c.span as f64,
        }
    }

    pub fn autoscale(&mut self) {
        if self.s.mode == Mode::Sa {
            self.sa_autoscale();
            return;
        }
        if self.view.latest.is_empty() {
            return;
        }
        let mut v = self.view.latest.clone();
        v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let noise = v[v.len() / 5];
        let peak = v[v.len() - 1 - v.len() / 1000];
        self.s.display.db_min = (noise - 10.0).floor();
        self.s.display.db_max = (peak + 10.0).max(noise + 30.0).ceil();
    }
}

/// The mode buttons in as few rows as fit in `width`.
fn mode_rows(ui: &egui::Ui, width: f32) -> Vec<&'static [Mode]> {
    // as in `mode_buttons`: text of 12.5 points, 5 points beside it, 3 between the buttons
    let font = egui::FontId::proportional(12.5);
    let w = |m: &Mode| ui.painter().layout_no_wrap(m.name().into(), font.clone(), Color32::WHITE).size().x + 13.0;
    let widths: Vec<f32> = Mode::ALL.iter().map(w).collect();
    for n in 1..4 {
        let per_row = Mode::ALL.len().div_ceil(n);
        if widths.chunks(per_row).all(|r| r.iter().sum::<f32>() <= width) {
            return Mode::ALL.chunks(per_row).collect();
        }
    }
    Mode::ALL.chunks(Mode::ALL.len().div_ceil(4)).collect()
}

pub fn dirs_home() -> std::path::PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| ".".into())
}

pub fn fmt_hz(f: f64) -> String {
    if f >= 1e6 {
        format!("{:.3} MHz", f / 1e6)
    } else if f >= 1e3 {
        let k = f / 1e3;
        if (k - k.round()).abs() < 1e-6 {
            format!("{k:.0} kHz")
        } else {
            format!("{k} kHz")
        }
    } else {
        format!("{f:.0} Hz")
    }
}

impl eframe::App for RfaApp {
    /// Runs before every `ui`, and instead of it while the window is minimised or covered: eframe
    /// draws nothing then. The airband watch and the search for balloons must go on, so do their share of the work here.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.hidden = ctx.input(|i| i.viewport().visible()) == Some(false);
        if self.hidden && (self.airband_watch.is_some() || self.auto_airband || self.s.mode == Mode::Balloon) {
            self.poll_status(ctx);
            self.airband_step();
            self.balloon_step();
            self.sync_engine(false);
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.apply_look(&ctx, frame);
        self.poll_status(&ctx);
        self.shortcuts(&ctx);
        self.check_audio();
        if let Some(t) = self.reconnect_at {
            if self.now() >= t {
                self.reconnect_at = None;
                self.reconnected_at = t;
                crate::log_line(&format!(
                    "reconnecting to the source (attempt {})",
                    self.reconnect_tries
                ));
                self.start();
                self.toast(format!(
                    "The receiver stopped; reconnecting (attempt {})…",
                    self.reconnect_tries
                ));
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(250));
            }
        }
        self.autosave_settings();
        self.scan_step();
        self.auto_scan_step();
        if self.auto_fm_scan && self.now() >= self.auto_next_at && self.auto_next_at > 0.0 {
            self.auto_fm_scan = false;
            self.auto_next_at = 0.0;
            self.start_fm_scan();
        }
        self.fm_scan_step();
        self.airband_step();
        self.balloon_step();
        if self.fm_scan.is_some() || self.auto_fm_scan {
            ctx.request_repaint_after(std::time::Duration::from_millis(50));
        }
        if self.auto_next_at < 0.0 && self.scan.is_none() {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
        if self.scan.is_some() || self.auto_scans > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }

        // minimized (0x0): keep the radio running but don't lay out panels in no space
        let r = ctx.content_rect();
        if r.width() < 200.0 || r.height() < 150.0 {
            self.sync_engine(false);
            return;
        }
        egui::Panel::top("top")
            .frame(
                egui::Frame::side_top_panel(ui.style())
                    .inner_margin(egui::Margin::symmetric(10, 8)),
            )
            .show(ui, |ui| self.top_bar(ui));
        egui::Panel::bottom("status").show(ui, |ui| self.status_bar(ui));
        if self.playback.is_some() {
            egui::Panel::bottom("playback").show(ui, |ui| self.playback_bar(ui));
        }
        self.lab_follow();
        self.main_area(ui);

        self.windows(&ctx);
        self.sync_engine(false);
        ctx.request_repaint_after(std::time::Duration::from_millis(100));
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, "settings", &self.s);
        self.next_settings_check = 0.0;
        self.autosave_settings();
    }

    fn on_exit(&mut self) {
        if self.airband_watch.is_some() {
            // the settings hold the watch's frequency and rate: put back the user's
            self.stop_airband_watch();
            self.next_settings_check = 0.0;
            self.autosave_settings();
        }
        self.airband.save(f64::INFINITY);
        // the end of a recording has to reach the disk, and the radio has to be closed
        if !self.engine.close(std::time::Duration::from_secs(5)) {
            crate::log_line("the engine didn't stop in time at exit");
        }
    }
}

/// Appends a line to %APPDATA%\\Etherlark\\dab_scan_log.txt (scan diagnostics).
fn scan_log_line(line: &str) {
    use std::io::Write;
    let Some(dir) = crate::config_dir() else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("dab_scan_log.txt"))
    {
        let _ = writeln!(f, "{} {}", chrono::Local::now().format("%H:%M:%S"), line);
    }
}
