//! Persistent settings, saved to %APPDATA%\Etherlark\settings.json whenever they change
//! (see `RfaApp::autosave_settings`).
//!
//! All structs derive serde's Serialize/Deserialize and most carry `#[serde(default)]`: a
//! field missing from an older settings file takes its `Default` value instead of failing the
//! whole load, so new options can be added freely. The enums are stored by variant name. A value
//! that this version can't read, such as a mode of a newer one, costs only itself: see
//! [`Settings::read`].

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Demodulation mode. Each mode's fixed parameters (rate, width limits, tuning steps) are
/// methods here, so adding a mode means adding a variant and filling in each `match`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Hash)]
pub enum Mode {
    Off,
    Am,
    Nfm,
    Wfm,
    Lsb,
    Usb,
    Cw,
    Dab,
    /// Test-signal analysis: FSK/OOK/ASK/Morse decoder, frequency trace, eye diagram
    Lab,
    /// Spectrum analyser: centre/span, RBW/VBW, zoom FFT, swept spans, markers, traces
    Sa,
    /// 2.4 GHz Wi-Fi: 802.11b beacons/probes, OFDM bursts, channel occupancy (HackRF, 20 MS/s)
    Wifi,
    /// Bluetooth Low Energy advertising on channels 37/38/39 (HackRF, 20 MS/s)
    Bt,
    /// Cable TV: sweep, DVB-C / DOCSIS carriers, QAM lock and transport stream (HackRF, 20 MS/s)
    Catv,
    /// Aircraft on 1090 MHz: Mode S and ADS-B (RTL-SDR or HackRF)
    Adsb,
    /// Ships on 162 MHz: AIS (RTL-SDR or HackRF)
    Ais,
    /// Pager messages: FLEX (P2000) and POCSAG
    Pager,
    /// Everything in one short-range band: remotes, weather and tyre sensors, smart home. Remote, Sensor and Home
    /// were modes of their own, and are still in older settings and bookmarks
    #[serde(alias = "Remote", alias = "Sensor", alias = "Home")]
    Ism,
    /// The Zigbee band of the ISM tab: Zigbee (Philips Hue and others) and Thread at 2.4 GHz. To the user it is part
    /// of ISM; here it is a mode of its own, as it needs another rate (HackRF, 20 MS/s), decoder and gains
    Zigbee,
    /// Weather balloons (radiosondes), 400 to 406 MHz
    Balloon,
    /// Very slow signals: waterfall of down to a few mHz, phase and frequency over time
    Slow,
}

impl Mode {
    /// Those with a button. `Zigbee` has none: it is chosen among the bands of ISM.
    pub const ALL: [Mode; 19] = [
        Mode::Off,
        Mode::Am,
        Mode::Nfm,
        Mode::Wfm,
        Mode::Lsb,
        Mode::Usb,
        Mode::Cw,
        Mode::Dab,
        Mode::Lab,
        Mode::Sa,
        Mode::Wifi,
        Mode::Bt,
        Mode::Catv,
        Mode::Adsb,
        Mode::Ais,
        Mode::Pager,
        Mode::Ism,
        Mode::Balloon,
        Mode::Slow,
    ];
    /// The mode whose button is lit.
    pub fn button(self) -> Mode {
        if self == Mode::Zigbee { Mode::Ism } else { self }
    }
    /// Fits in the 12 to 36 kHz that a web receiver sends.
    pub fn narrow(self) -> bool {
        matches!(self, Mode::Off | Mode::Am | Mode::Nfm | Mode::Lsb | Mode::Usb | Mode::Cw | Mode::Slow)
    }
    /// What the Wi-Fi / Bluetooth decoder receives in this mode, if anything.
    pub fn wireless(self) -> Option<crate::wireless::Mode> {
        match self {
            Mode::Wifi => Some(crate::wireless::Mode::Wifi),
            Mode::Bt => Some(crate::wireless::Mode::Bt),
            _ => None,
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Mode::Off => "OFF",
            Mode::Am => "AM",
            Mode::Nfm => "NFM",
            Mode::Wfm => "WFM",
            Mode::Lsb => "LSB",
            Mode::Usb => "USB",
            Mode::Cw => "CW",
            Mode::Dab => "DAB+",
            Mode::Lab => "LAB",
            Mode::Sa => "SA",
            Mode::Wifi => "WIFI",
            Mode::Bt => "BT",
            Mode::Catv => "CATV",
            Mode::Adsb => "ADS-B",
            Mode::Ais => "AIS",
            Mode::Pager => "PAGER",
            Mode::Ism => "ISM",
            Mode::Zigbee => "ISM Zigbee",
            Mode::Balloon => "BALLOON",
            Mode::Slow => "SLOW",
        }
    }
    pub fn description(self) -> &'static str {
        match self {
            Mode::Off => "Spectrum and waterfall only",
            Mode::Am => "Amplitude modulation: aviation, CB, shortwave broadcast",
            Mode::Nfm => "Narrow FM: PMR, ham repeaters",
            Mode::Wfm => "Wide FM: broadcast radio, stereo and RDS",
            Mode::Lsb => "Lower sideband: HF voice below 10 MHz",
            Mode::Usb => "Upper sideband: HF/VHF voice above 10 MHz",
            Mode::Cw => "Continuous wave: Morse code",
            Mode::Dab => "DAB/DAB+ digital radio (Band III)",
            Mode::Lab => "Test signals: FSK/OOK/ASK/Morse decoder, frequency trace, eye diagram",
            Mode::Sa => {
                "Spectrum analyser: centre/span, RBW/VBW, swept spans, markers, traces, zero span"
            }
            Mode::Wifi => {
                "Wi-Fi 2.4 and 5 GHz: networks, devices, channel occupancy, packet timing (HackRF)"
            }
            Mode::Bt => {
                "Bluetooth: devices nearby and active connections (HackRF)"
            }
            Mode::Catv => {
                "Cable TV: sweep, DVB-C and DOCSIS carriers, QAM constellation, MER, services (HackRF)"
            }
            Mode::Adsb => "Aircraft on 1090 MHz: position, altitude, speed, callsign (ADS-B and Mode S)",
            Mode::Ais => "Ships on 162 MHz: position, speed, name, destination (AIS)",
            Mode::Pager => "Pager messages: FLEX (Dutch P2000) and POCSAG",
            Mode::Ism => "Remotes, weather and tyre sensors, and smart home: everything at 433 or 868 MHz in one table, with filters. Also Zigbee, such as Philips Hue, at 2.4 GHz (HackRF)",
            Mode::Zigbee => "Philips Hue and other Zigbee smart homes, and Thread: who talks to whom at 2.4 GHz (HackRF)",
            Mode::Balloon => "Weather balloons at 400 to 406 MHz: position, height, temperature, humidity and wind, with a map",
            Mode::Slow => "Very slow signals, 1 baud and less: fine waterfall, phase and frequency over time, drift tracking",
        }
    }
    /// Demodulator input rate.
    pub fn baseband_rate(self) -> u32 {
        match self {
            Mode::Off | Mode::Sa => 48_000,
            Mode::Am | Mode::Nfm | Mode::Lsb | Mode::Usb => 96_000,
            Mode::Wfm => 192_000,
            Mode::Cw => 48_000,
            Mode::Dab => 2_048_000,
            Mode::Lab => 192_000,
            Mode::Wifi | Mode::Bt | Mode::Catv | Mode::Zigbee => 20_000_000,
            Mode::Adsb => 2_400_000,
            Mode::Ais => 1_024_000,
            Mode::Pager => crate::pager::fsk::RATE as u32,
            Mode::Ism | Mode::Balloon => 2_400_000,
            Mode::Slow => crate::slow::RATE as u32,
        }
    }
    pub fn width_range(self) -> (u32, u32) {
        match self {
            Mode::Off => (0, 50_000),
            Mode::Sa => (0, 0),
            Mode::Am => (3_000, 20_000),
            Mode::Nfm => (5_000, 25_000),
            Mode::Wfm => (30_000, 95_000),
            Mode::Lsb | Mode::Usb => (1_500, 5_000),
            Mode::Cw => (100, 600),
            Mode::Dab => (768_000, 768_000),
            Mode::Lab => (1_000, 90_000),
            Mode::Wifi => (10_000_000, 10_000_000),
            Mode::Bt => (1_000_000, 1_000_000),
            Mode::Catv => (4_000_000, 4_000_000),
            Mode::Adsb => (1_000_000, 1_000_000),
            Mode::Ais => (37_500, 37_500),
            Mode::Pager => (7_000, 7_000),
            Mode::Ism => (1_080_000, 1_080_000),
            Mode::Zigbee => (1_000_000, 1_000_000),
            Mode::Balloon => (10_000, 10_000),
            Mode::Slow => (150, 150),
        }
    }
    pub fn default_width(self) -> u32 {
        match self {
            Mode::Off | Mode::Sa => 0,
            Mode::Am => 10_000,
            Mode::Nfm => 12_500,
            Mode::Wfm => 95_000,
            Mode::Lsb | Mode::Usb => 2_800,
            Mode::Cw => 200,
            Mode::Dab => 768_000,
            Mode::Lab => 40_000,
            Mode::Wifi => 10_000_000,
            Mode::Bt => 1_000_000,
            Mode::Catv => 4_000_000,
            Mode::Adsb => 1_000_000,
            Mode::Ais => 37_500,
            Mode::Pager => 7_000,
            Mode::Ism => 1_080_000,
            Mode::Zigbee => 1_000_000,
            Mode::Balloon => 10_000,
            Mode::Slow => 150,
        }
    }
    pub fn tune_steps(self) -> &'static [u32] {
        match self {
            Mode::Off => &[1_000, 10_000, 100_000],
            Mode::Sa => &[1_000, 10_000, 100_000, 1_000_000],
            Mode::Am => &[100, 1_000, 5_000, 9_000, 10_000],
            Mode::Nfm => &[100, 250, 500, 1_000, 6_250, 12_500, 25_000],
            Mode::Wfm => &[10_000, 50_000, 100_000, 200_000],
            Mode::Lsb | Mode::Usb => &[10, 50, 100, 500, 1_000],
            Mode::Cw => &[10, 20, 50, 100, 500],
            Mode::Dab => &[1_000, 8_000, 16_000],
            Mode::Lab => &[100, 1_000, 5_000, 12_500, 25_000, 100_000],
            Mode::Wifi => &[5_000_000],
            Mode::Bt => &[24_000_000],
            Mode::Catv => &[250_000, 1_000_000, 8_000_000],
            Mode::Adsb => &[1_000_000],
            Mode::Ais => &[25_000],
            Mode::Pager => &[1_000, 12_500, 25_000],
            Mode::Ism | Mode::Balloon => &[1_000_000],
            Mode::Zigbee => &[5_000_000],
            Mode::Slow => &[1, 10, 50, 100, 500, 1_000],
        }
    }
    pub fn default_step(self) -> u32 {
        match self {
            Mode::Off => 10_000,
            Mode::Sa => 100_000,
            Mode::Am => 1_000,
            Mode::Nfm => 12_500,
            Mode::Wfm => 100_000,
            Mode::Lsb | Mode::Usb => 100,
            Mode::Cw => 50,
            Mode::Dab => 16_000,
            Mode::Lab => 1_000,
            Mode::Wifi => 5_000_000,
            Mode::Bt => 24_000_000,
            Mode::Catv => 8_000_000,
            Mode::Adsb => 1_000_000,
            Mode::Ais => 25_000,
            Mode::Pager => 12_500,
            Mode::Ism | Mode::Balloon => 1_000_000,
            Mode::Zigbee => 5_000_000,
            Mode::Slow => 10,
        }
    }
    /// The channel's extent relative to the channel frequency, for the spectrum overlay
    /// (and for the channel power measurement in the engine).
    pub fn passband(self, width: u32) -> (f64, f64) {
        let w = width as f64;
        match self {
            // (the balloons have marks of their own)
            Mode::Off | Mode::Sa | Mode::Balloon => (0.0, 0.0),
            Mode::Am | Mode::Nfm | Mode::Wfm | Mode::Dab | Mode::Lab | Mode::Wifi | Mode::Bt | Mode::Catv
            | Mode::Adsb | Mode::Ais | Mode::Pager | Mode::Ism | Mode::Zigbee | Mode::Slow => (-w, w),
            Mode::Lsb => (-w, 0.0),
            Mode::Usb => (0.0, w),
            Mode::Cw => (-w / 2.0, w / 2.0),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum SourceKind {
    RtlSdr,
    HackRf,
    RtlTcp,
    /// KiwiSDR or Web-888 on the internet
    Kiwi,
    File,
}

impl SourceKind {
    pub const ALL: [SourceKind; 5] = [
        SourceKind::RtlSdr,
        SourceKind::HackRf,
        SourceKind::RtlTcp,
        SourceKind::Kiwi,
        SourceKind::File,
    ];
    pub fn name(self) -> &'static str {
        match self {
            SourceKind::RtlSdr => "RTL-SDR",
            SourceKind::HackRf => "HackRF",
            SourceKind::RtlTcp => "rtl_tcp (network)",
            SourceKind::Kiwi => "Web receiver (KiwiSDR, Web-888)",
            SourceKind::File => "IQ file",
        }
    }
    pub fn sample_rates(self) -> &'static [u32] {
        match self {
            SourceKind::RtlSdr | SourceKind::RtlTcp => &[
                1_000_000, 1_024_000, 1_400_000, 1_800_000, 2_000_000, 2_048_000, 2_400_000,
                2_560_000, 2_880_000, 3_200_000,
            ],
            SourceKind::HackRf => &[
                2_000_000, 2_048_000, 4_000_000, 6_000_000, 8_000_000, 10_000_000, 12_500_000,
                16_000_000, 20_000_000,
            ],
            // the receiver decides; the app takes over what it sends
            SourceKind::Kiwi => &[12_000, 20_250, 24_000, 36_000],
            SourceKind::File => &[],
        }
    }
    pub fn default_rate(self) -> u32 {
        match self {
            SourceKind::HackRf => 8_000_000,
            SourceKind::Kiwi => 12_000,
            _ => 2_400_000,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum FileFormat {
    Cu8,
    Cs8,
    Cs16,
    Cf32,
}

impl FileFormat {
    pub const ALL: [FileFormat; 4] = [
        FileFormat::Cu8,
        FileFormat::Cs8,
        FileFormat::Cs16,
        FileFormat::Cf32,
    ];
    pub fn name(self) -> &'static str {
        match self {
            FileFormat::Cu8 => "8-bit unsigned (RTL-SDR, .cu8)",
            FileFormat::Cs8 => "8-bit signed (HackRF, .cs8)",
            FileFormat::Cs16 => "16-bit signed (.cs16)",
            FileFormat::Cf32 => "32-bit float (.cf32)",
        }
    }
    pub fn ext(self) -> &'static str {
        match self {
            FileFormat::Cu8 => "cu8",
            FileFormat::Cs8 => "cs8",
            FileFormat::Cs16 => "cs16",
            FileFormat::Cf32 => "cf32",
        }
    }
    pub fn bytes_per_sample(self) -> usize {
        match self {
            FileFormat::Cu8 | FileFormat::Cs8 => 2,
            FileFormat::Cs16 => 4,
            FileFormat::Cf32 => 8,
        }
    }
    pub fn from_ext(ext: &str) -> Option<Self> {
        match ext.to_ascii_lowercase().as_str() {
            "cu8" | "raw" | "bin" => Some(FileFormat::Cu8),
            "cs8" | "iq" => Some(FileFormat::Cs8),
            "cs16" => Some(FileFormat::Cs16),
            "cf32" | "fc32" => Some(FileFormat::Cf32),
            _ => None,
        }
    }
}

/// Everything about the input. Sent to the engine as a whole (`Cmd::Start` / `Cmd::Source`);
/// each source compares it with the previous one and applies only the differences.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SourceConfig {
    pub kind: SourceKind,
    /// Centre frequency as displayed (Hz, including `freq_offset`); see `source::hw_freq`.
    pub frequency: u64,
    pub sample_rate: u32,
    /// Added to the displayed frequency (up/down converter), Hz
    pub freq_offset: i64,
    pub ppm: i32,
    // RTL-SDR
    pub rtl_device_index: u32,
    pub rtl_agc: bool,
    pub rtl_manual_gain: bool,
    /// tenths of dB
    pub rtl_gain: i32,
    pub rtl_bias_tee: bool,
    /// 0 off, 1 I, 2 Q
    pub rtl_direct_sampling: u32,
    /// small USB transfers (8 ms instead of 50 ms) for fast retuning: SA sweeps
    pub low_latency: bool,
    // HackRF: RF amp on/off (+14 dB), LNA 0-40 dB in 8 dB steps, VGA 0-62 dB in 2 dB steps
    pub hackrf_amp: bool,
    pub hackrf_lna: u32,
    pub hackrf_vga: u32,
    pub hackrf_bias_tee: bool,
    // rtl_tcp
    pub tcp_host: String,
    pub tcp_port: u16,
    // web receiver: address as host:port, and its gain (dB) when its AGC is off
    pub kiwi_address: String,
    pub kiwi_agc: bool,
    pub kiwi_gain: u32,
    // file
    pub file_path: String,
    pub file_format: FileFormat,
    pub file_rate: u32,
    pub file_frequency: u64,
    pub file_repeat: bool,
}

impl Default for SourceConfig {
    fn default() -> Self {
        Self {
            kind: SourceKind::RtlSdr,
            frequency: 97_000_000,
            sample_rate: 2_400_000,
            freq_offset: 0,
            ppm: 0,
            rtl_device_index: 0,
            rtl_agc: false,
            rtl_manual_gain: true,
            rtl_gain: 340,
            rtl_bias_tee: false,
            rtl_direct_sampling: 0,
            low_latency: false,
            hackrf_amp: true,
            hackrf_lna: 24,
            hackrf_vga: 40,
            hackrf_bias_tee: false,
            tcp_host: "127.0.0.1".into(),
            tcp_port: 1234,
            kiwi_address: String::new(),
            kiwi_agc: true,
            kiwi_gain: 50,
            file_path: String::new(),
            file_format: FileFormat::Cu8,
            file_rate: 2_400_000,
            file_frequency: 100_000_000,
            file_repeat: true,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ColorMap {
    Gqrx,
    Jet,
    Turbo,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct DisplayConfig {
    pub fft_size: usize,
    pub averaging: usize,
    pub frame_rate: u32,
    pub db_min: f32,
    pub db_max: f32,
    pub colormap: ColorMap,
    pub peak_hold: bool,
    pub fill_spectrum: bool,
    /// Fraction of the plot area given to the spectrum (rest is waterfall)
    pub split: f32,
    pub ui_scale: f32,
    /// Go below `ui_scale` in a window that is too small for it
    pub fit_window: bool,
    /// Widths of the panels the user dragged, by name (`ui::layout`)
    pub panels: std::collections::BTreeMap<String, f32>,
    pub dark: bool,
}

impl Default for DisplayConfig {
    fn default() -> Self {
        Self {
            fft_size: 8192,
            averaging: 3,
            frame_rate: 30,
            db_min: -110.0,
            db_max: -20.0,
            colormap: ColorMap::Gqrx,
            peak_hold: false,
            fill_spectrum: true,
            split: 0.4,
            ui_scale: 1.25,
            fit_window: true,
            panels: Default::default(),
            dark: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Bookmark {
    pub name: String,
    pub frequency: u64,
    pub mode: Mode,
    pub width: u32,
    #[serde(default)]
    pub notes: String,
}

/// The whole persisted state. The UI edits `RfaApp::s` directly; changes reach the engine
/// through `RfaApp`'s helpers and are saved by comparing against the last saved copy.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub source: SourceConfig,
    pub display: DisplayConfig,
    pub mode: Mode,
    /// Channel frequency (Hz, as displayed, i.e. including the converter offset)
    pub channel_freq: u64,
    /// Per-mode channel width and tuning step, keyed by `Mode::name()` ("WFM" → 95000).
    /// Accessed through `width()` / `step()`, which fall back to the mode's default.
    pub widths: std::collections::HashMap<String, u32>,
    pub steps: std::collections::HashMap<String, u32>,
    pub volume: f32,
    pub muted: bool,
    pub squelch_enabled: bool,
    pub squelch_db: f32,
    pub wfm_stereo: bool,
    pub deemphasis_us: f32,
    pub rds_enabled: bool,
    pub audio_device: String,
    pub record_dir: String,
    pub record_only_squelch: bool,
    pub record_stop_mb: u32,
    pub record_stop_sec: u32,
    pub bookmarks: Vec<Bookmark>,
    pub dab_channel: String,
    /// Ensemble key ("e<id>" / "f<kHz>") → last service played there.
    pub dab_last_service: std::collections::HashMap<String, u32>,
    /// Ensembles found by DAB scans; those that the last scan missed are marked.
    pub dab_ensembles: Vec<crate::dab::model::SavedEnsemble>,
    /// DAB scan: seconds to wait for sync on each channel before "no signal" (2–20).
    pub dab_scan_dwell_s: f32,
    /// Stations found by the last FM scan, in frequency order.
    pub fm_presets: Vec<crate::fmscan::FmPreset>,
    pub fm_scan: crate::fmscan::FmScanConfig,
    pub show_side_panel: bool,
    pub show_info_panel: bool,
    /// LAB mode (test-signal analysis) and the ADF Lab link
    pub lab: LabConfig,
    /// WIFI and BT modes
    pub wireless: WirelessConfig,
    /// SA mode
    pub sa: SaConfig,
    /// CATV mode
    pub catv: CatvConfig,
    /// ADS-B mode
    pub adsb: AdsbConfig,
    /// AIS mode
    pub ais: AisConfig,
    /// PAGER mode
    pub pager: PagerConfig,
    /// smart home devices
    pub home: HomeConfig,
    /// ISM mode
    pub ism: IsmConfig,
    pub zigbee: ZigbeeConfig,
    /// BALLOON mode
    pub balloon: BalloonConfig,
    /// SLOW mode
    pub slow: crate::slow::SlowConfig,
    /// The airband window
    pub airband: crate::airband::AirbandConfig,
}

/// Settings of the source that a mode replaces while it is on.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Gains {
    pub rtl_agc: bool,
    pub rtl_manual: bool,
    pub rtl_gain: i32,
    pub amp: bool,
    pub lna: u32,
    pub vga: u32,
}

impl Gains {
    pub fn of(s: &SourceConfig) -> Self {
        Self {
            rtl_agc: s.rtl_agc,
            rtl_manual: s.rtl_manual_gain,
            rtl_gain: s.rtl_gain,
            amp: s.hackrf_amp,
            lna: s.hackrf_lna,
            vga: s.hackrf_vga,
        }
    }
    pub fn apply(&self, s: &mut SourceConfig) {
        s.rtl_agc = self.rtl_agc;
        s.rtl_manual_gain = self.rtl_manual;
        s.rtl_gain = self.rtl_gain;
        s.hackrf_amp = self.amp;
        s.hackrf_lna = self.lna;
        s.hackrf_vga = self.vga;
    }
}

/// Order of the aircraft table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum AircraftOrder {
    Callsign,
    Distance,
    Altitude,
    Signal,
}

/// Settings for the ADS-B mode. Its gains are its own: the signals are weak and come through a
/// different antenna.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AdsbConfig {
    /// position of the antenna, degrees; stays in this file
    pub home: Option<(f64, f64)>,
    pub gains: Gains,
    pub order: AircraftOrder,
    /// the source before entering the mode (rate, frequency, gains), put back on leaving
    pub restore: Option<(u32, u64, Gains)>,
}

impl Default for AdsbConfig {
    fn default() -> Self {
        Self {
            home: None,
            gains: Gains { rtl_agc: false, rtl_manual: true, rtl_gain: 496, amp: true, lna: 40, vga: 40 },
            order: AircraftOrder::Callsign,
            restore: None,
        }
    }
}

/// Order of the ships in the table.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum ShipOrder {
    Name,
    Distance,
    Speed,
    Length,
    Signal,
}

/// Settings for the AIS mode. Its gains are its own, like those of ADS-B; the position of the
/// antenna is the one in [`AdsbConfig::home`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct AisConfig {
    pub gains: Gains,
    pub order: ShipOrder,
    /// also show stations on the coast, buoys and beacons
    pub others: bool,
    /// the source before entering the mode (rate, frequency, gains), put back on leaving
    pub restore: Option<(u32, u64, Gains)>,
}

impl Default for AisConfig {
    fn default() -> Self {
        Self {
            gains: Gains { rtl_agc: false, rtl_manual: true, rtl_gain: 386, amp: false, lna: 32, vga: 30 },
            order: ShipOrder::Distance,
            others: true,
            restore: None,
        }
    }
}

/// Settings for the PAGER mode.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct PagerConfig {
    /// channel, Hz
    pub freq: u64,
    /// show blocks instead of the texts, for screenshots or when others are looking
    pub cover: bool,
}

impl Default for PagerConfig {
    fn default() -> Self {
        Self { freq: crate::pager::CHANNELS[0].1, cover: false }
    }
}

/// Smart home devices.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct HomeConfig {
    /// names the user gave to devices; they stay in this file. The key is `Device::key`.
    pub names: std::collections::BTreeMap<String, String>,
}

/// A device that the user doesn't want to see.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct HiddenDevice {
    pub type_name: String,
    /// see `ism::Id::mark`: not the number of the device
    pub mark: u16,
    /// for the list of hidden devices: its name or channel, and the day; without its number
    pub label: String,
}

/// Settings for the ISM mode. Its gains are its own: many of the devices are close by, so less is enough.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IsmConfig {
    /// middle of the band, Hz: one of `ism::BANDS`, or a frequency that was typed
    pub freq: u64,
    /// show blocks instead of codes, numbers and addresses
    pub cover: bool,
    /// one row per device instead of one per message
    pub per_device: bool,
    /// the smart home devices with their time line and counters, instead of the table
    pub smart_home: bool,
    /// the Zigbee band was the last one used: the ISM button goes back to it
    pub zigbee: bool,
    pub filter: IsmFilter,
    pub gains: Gains,
    /// the source before entering the mode (rate, frequency, gains), put back on leaving
    pub restore: Option<(u32, u64, Gains)>,
}

impl Default for IsmConfig {
    fn default() -> Self {
        Self {
            freq: crate::ism::BANDS[0].1,
            cover: false,
            per_device: true,
            smart_home: false,
            zigbee: false,
            filter: IsmFilter::default(),
            gains: Gains { rtl_agc: false, rtl_manual: true, rtl_gain: 297, amp: false, lna: 24, vga: 24 },
            restore: None,
        }
    }
}

/// Settings for the Zigbee band of ISM, with its own gains. Whether numbers are covered is in `IsmConfig`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ZigbeeConfig {
    /// 11 to 26, or `zigbee::ALL` for all in turn
    pub channel: u8,
    /// how long to stay on four channels when taking all in turn
    pub dwell_ms: u32,
    /// kinds of packets in the list
    pub confirmations: bool,
    pub upkeep: bool,
    /// names the user gave to devices; they stay in this file. The key is from `zigbee::Seen::keys`.
    pub names: std::collections::BTreeMap<String, String>,
    pub gains: Gains,
    /// the source before entering the mode (rate, frequency, gains), put back on leaving
    pub restore: Option<(u32, u64, Gains)>,
}

impl Default for ZigbeeConfig {
    fn default() -> Self {
        Self {
            channel: crate::zigbee::ALL,
            dwell_ms: 2000,
            confirmations: false,
            upkeep: true,
            names: Default::default(),
            gains: Gains { rtl_agc: false, rtl_manual: true, rtl_gain: 297, amp: true, lna: 24, vga: 20 },
            restore: None,
        }
    }
}

/// Settings for the BALLOON mode, with gains of its own. The antenna's position is that of the ADS-B mode.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BalloonConfig {
    /// middle of what is received, Hz: one of `sonde::PARTS`, or `sonde::ALL`
    pub freq: u64,
    /// go through the parts of the band until a balloon is heard
    pub search: bool,
    pub gains: Gains,
    /// the source before entering the mode (rate, frequency, gains), put back on leaving
    pub restore: Option<(u32, u64, Gains)>,
}

impl Default for BalloonConfig {
    fn default() -> Self {
        Self {
            freq: crate::sonde::PARTS[0],
            search: true,
            // (nothing clips with these in the lab, and the HackRF adds the least noise of its own)
            gains: Gains { rtl_agc: false, rtl_manual: true, rtl_gain: 496, amp: true, lna: 40, vga: 24 },
            restore: None,
        }
    }
}

/// What the table of the ISM mode shows.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IsmFilter {
    pub home: bool,
    pub weather: bool,
    pub tyres: bool,
    pub remotes: bool,
    pub unknown: bool,
    /// smart home packets of these kinds
    pub confirmations: bool,
    pub wake_ups: bool,
    /// types that are hidden, such as "Tado"
    pub types: std::collections::BTreeSet<String>,
    pub devices: Vec<HiddenDevice>,
}

impl Default for IsmFilter {
    fn default() -> Self {
        Self {
            home: true,
            weather: true,
            tyres: true,
            remotes: true,
            unknown: true,
            confirmations: true,
            wake_ups: true,
            types: Default::default(),
            devices: Vec::new(),
        }
    }
}

/// Settings for the CATV mode. The HackRF gains are kept apart from the other modes' gains:
/// cable levels are much higher than antenna levels, so the mode starts low (amp off).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CatvConfig {
    /// sweep range, MHz
    pub start_mhz: f64,
    pub stop_mhz: f64,
    /// keep sweeping (and averaging) instead of one sweep
    pub continuous: bool,
    pub hackrf_amp: bool,
    pub hackrf_lna: u32,
    pub hackrf_vga: u32,
    /// channel last locked, Hz
    pub lock_freq: u64,
    /// table filter: show only QAM channels
    pub only_qam: bool,
    /// the source settings before entering CATV (rate, frequency, amp, LNA, VGA), put back on
    /// leaving; persisted so that quitting in CATV mode doesn't lose them
    pub restore: Option<(u32, u64, bool, u32, u32)>,
}

impl Default for CatvConfig {
    fn default() -> Self {
        Self {
            start_mhz: 100.0,
            stop_mhz: 1000.0,
            continuous: false,
            hackrf_amp: false,
            hackrf_lna: 16,
            hackrf_vga: 16,
            lock_freq: 0,
            only_qam: false,
            restore: None,
        }
    }
}

/// How a trace is updated from new spectra.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TraceMode {
    Off,
    /// each new spectrum replaces the trace
    Clear,
    MaxHold,
    MinHold,
    /// running average (power) of the spectra since the last clear
    Average,
    /// frozen: kept as it is
    View,
    /// trace 1 − trace 2 (trace 3 only), drawn around the middle graticule line = 0 dB
    Diff,
}
impl TraceMode {
    pub const ALL: [TraceMode; 6] = [
        TraceMode::Clear,
        TraceMode::MaxHold,
        TraceMode::MinHold,
        TraceMode::Average,
        TraceMode::View,
        TraceMode::Off,
    ];
    pub fn name(self) -> &'static str {
        match self {
            TraceMode::Off => "Off",
            TraceMode::Clear => "Clear/write",
            TraceMode::MaxHold => "Max hold",
            TraceMode::MinHold => "Min hold",
            TraceMode::Average => "Average",
            TraceMode::View => "View (freeze)",
            TraceMode::Diff => "T1 − T2",
        }
    }
}

/// How the bins under one screen column become one plotted point.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Detector {
    Peak,
    Sample,
    Average,
    NegPeak,
}
impl Detector {
    pub const ALL: [Detector; 4] = [
        Detector::Peak,
        Detector::Sample,
        Detector::Average,
        Detector::NegPeak,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Detector::Peak => "Peak",
            Detector::Sample => "Sample",
            Detector::Average => "Average (RMS)",
            Detector::NegPeak => "Negative peak",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MarkerKind {
    Normal,
    /// relative to marker 1
    Delta,
    /// noise density, dB/Hz
    Noise,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SaMarker {
    pub on: bool,
    pub freq: f64,
    pub kind: MarkerKind,
    /// follow the highest peak on every update
    pub track: bool,
    /// frequency counter: report the interpolated frequency of the signal under the marker
    #[serde(default)]
    pub count: bool,
}
impl Default for SaMarker {
    fn default() -> Self {
        Self {
            on: false,
            freq: 0.0,
            kind: MarkerKind::Normal,
            track: false,
            count: false,
        }
    }
}

/// Settings for SA (spectrum analyser) mode.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct SaConfig {
    pub center: u64,
    /// Hz, 0 = zero span
    pub span: u64,
    pub rbw_auto: bool,
    pub rbw: u32,
    /// RBW/VBW ratio = spectra averaged per update
    pub vbw_ratio: u32,
    pub ref_db: f32,
    pub db_div: f32,
    pub detector: Detector,
    pub traces: [TraceMode; 3],
    pub dc_notch: bool,
    /// calibration: dBFS + cal_db = dBm (valid for the gain it was measured at)
    pub cal_on: bool,
    pub cal_db: f32,
    pub cal_gain: String,
    /// known signal for the calibration: generator level and attenuation in between
    pub cal_level_dbm: f32,
    pub cal_atten_db: f32,
    pub markers: [SaMarker; 4],
    pub active_marker: usize,
    pub limit_on: bool,
    pub limit_db: f32,
    /// a mask (points "offset kHz : dB", relative to the centre) instead of a flat line
    pub mask_on: bool,
    pub mask_text: String,
    /// mask levels relative to the highest peak (dBc) rather than absolute
    pub mask_dbc: bool,
    pub chpow_on: bool,
    pub chpow_bw: u32,
    /// adjacent-channel spacing for ACPR, 0 = off
    pub acp_spacing: u32,
    /// zero span: trace time (ms), video trigger
    pub zs_ms: f32,
    pub zs_trigger: bool,
    pub zs_trig_db: f32,
    /// choose the sample rate from the span (low for narrow spans, the fastest for sweeps)
    pub auto_rate: bool,
}
impl Default for SaConfig {
    fn default() -> Self {
        Self {
            center: 0,
            span: 1_000_000,
            rbw_auto: true,
            rbw: 1_000,
            vbw_ratio: 1,
            ref_db: -10.0,
            db_div: 10.0,
            detector: Detector::Peak,
            traces: [TraceMode::Clear, TraceMode::Off, TraceMode::Off],
            dc_notch: true,
            cal_on: false,
            cal_db: 0.0,
            cal_gain: String::new(),
            cal_level_dbm: -4.0,
            cal_atten_db: 20.0,
            markers: Default::default(),
            active_marker: 0,
            limit_on: false,
            limit_db: -40.0,
            mask_on: false,
            mask_text: "-50:-60, -12.5:-60, -12.5:-25, -6.25:-25, -6.25:0, 6.25:0, 6.25:-25, 12.5:-25, 12.5:-60, 50:-60".into(),
            mask_dbc: true,
            chpow_on: false,
            chpow_bw: 25_000,
            acp_spacing: 0,
            zs_ms: 20.0,
            zs_trigger: false,
            zs_trig_db: -40.0,
            auto_rate: true,
        }
    }
}

/// RBW for a span when RBW is automatic: about span/600, on a 1-3-10 grid.
pub fn auto_rbw(span: f64) -> u32 {
    let raw = (span / 600.0).max(1.0);
    let e = raw.log10().floor();
    let b = 10f64.powf(e);
    let m = raw / b;
    let k = if m >= 3.0 { 3.0 } else { 1.0 };
    (k * b) as u32
}

/// Settings for the WIFI and BT modes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct WirelessConfig {
    /// Wi-Fi channel 1–13
    pub wifi_channel: u8,
    /// 5 GHz band instead of 2.4 GHz, and the channel used there (36–165)
    pub wifi_band5: bool,
    pub wifi_channel5: u8,
    pub wifi_scan: bool,
    pub wifi_dwell_ms: u32,
    /// burst detector threshold above the noise floor, dB
    pub threshold_db: f32,
    /// BT mode: BLE advertising channel 37/38/39, 0 = cycle through all three; or classic
    /// Bluetooth, see [`crate::wireless::CLASSIC_CYCLE`]; 111–114 or 110 for Logitech's devices,
    /// 121–124 or 120 for Low Energy connections
    pub ble_channel: u8,
    pub ble_dwell_ms: u32,
    /// leave keep-alives and ACKs out of the lists of Logitech and connection packets
    pub logitech_hide_upkeep: bool,
    /// width of the Wi-Fi packet timing strip, ms
    pub timing_ms: u32,
}
impl Default for WirelessConfig {
    fn default() -> Self {
        Self {
            wifi_channel: 6,
            wifi_band5: false,
            wifi_channel5: 36,
            wifi_scan: false,
            wifi_dwell_ms: 400,
            threshold_db: 6.0,
            ble_channel: 37,
            ble_dwell_ms: 2000,
            logitech_hide_upkeep: false,
            timing_ms: 100,
        }
    }
}

/// Settings for LAB mode and the link to an ADF Lab transmitter.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LabConfig {
    pub modulation: crate::dsp::lab::LabMod,
    pub baud: f32,
    pub baud_auto: bool,
    /// trace window, seconds
    pub window_s: f32,
    pub trigger: bool,
    /// poll an ADF Lab transmitter for its settings (http://host/api/rf)
    pub link: bool,
    pub link_host: String,
    /// follow the transmitter: copy its modulation/rate and keep the channel on its frequency
    pub follow: bool,
}
impl Default for LabConfig {
    fn default() -> Self {
        Self {
            modulation: Default::default(),
            baud: 100.0,
            baud_auto: false,
            window_s: 0.2,
            trigger: true,
            link: false,
            link_host: "adflab.local".into(),
            follow: true,
        }
    }
}

/// Puts `new` into `all` at `path`, or as much of it as can be read as [`Settings`].
fn take_over(all: &mut Value, path: &mut Vec<String>, new: &Value) {
    fn at<'a>(all: &'a mut Value, path: &[String]) -> &'a mut Value {
        // indexing makes a missing entry of an object
        path.iter().fold(all, |v, k| &mut v[k.as_str()])
    }
    let readable = |all: &Value| Settings::deserialize(all).is_ok();
    let old = all.clone();
    *at(all, path) = new.clone();
    if readable(all) {
        return;
    }
    *all = old;
    match new {
        // a section: its values one by one
        Value::Object(map) if at(&mut all.clone(), path).is_object() => {
            for (k, v) in map {
                path.push(k.clone());
                take_over(all, path, v);
                path.pop();
            }
        }
        // a list, such as the bookmarks: without the entries that can't be read
        Value::Array(list) => {
            let mut good = Vec::new();
            for v in list {
                let old = all.clone();
                good.push(v.clone());
                *at(all, path) = Value::Array(good.clone());
                if !readable(all) {
                    good.pop();
                    *all = old;
                }
            }
        }
        _ => {}
    }
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            source: SourceConfig::default(),
            display: DisplayConfig::default(),
            mode: Mode::Wfm,
            channel_freq: 97_000_000,
            widths: Default::default(),
            steps: Default::default(),
            volume: 0.7,
            muted: false,
            squelch_enabled: false,
            squelch_db: -80.0,
            wfm_stereo: true,
            deemphasis_us: 50.0,
            rds_enabled: true,
            audio_device: String::new(),
            record_dir: String::new(),
            record_only_squelch: false,
            record_stop_mb: 0,
            record_stop_sec: 0,
            bookmarks: Vec::new(),
            dab_channel: "12C".into(),
            dab_last_service: Default::default(),
            dab_ensembles: Vec::new(),
            dab_scan_dwell_s: 5.0,
            fm_presets: Vec::new(),
            fm_scan: Default::default(),
            show_side_panel: true,
            show_info_panel: true,
            lab: LabConfig::default(),
            wireless: WirelessConfig::default(),
            catv: CatvConfig::default(),
            adsb: AdsbConfig::default(),
            ais: AisConfig::default(),
            pager: PagerConfig::default(),
            home: HomeConfig::default(),
            ism: IsmConfig::default(),
            zigbee: ZigbeeConfig::default(),
            balloon: BalloonConfig::default(),
            slow: Default::default(),
            airband: Default::default(),
            sa: SaConfig::default(),
        }
    }
}

impl Settings {
    /// Reads the settings file. What can't be read keeps its default, and the second value is
    /// false. None: the text isn't JSON.
    pub fn read(js: &str) -> Option<(Self, bool)> {
        let file: Value = serde_json::from_str(js).ok()?;
        if let Ok(mut s) = Self::deserialize(&file) {
            s.from_old_modes(&file);
            return Some((s, true));
        }
        if !file.is_object() {
            return None;
        }
        // Start with the defaults and put in the values one by one, each only if all of it can
        // still be read then.
        let mut all = serde_json::to_value(Self::default()).ok()?;
        take_over(&mut all, &mut Vec::new(), &file);
        let mut s: Self = serde_json::from_value(all).ok()?;
        s.from_old_modes(&file);
        Some((s, false))
    }

    /// Takes over what matters from a file with the REMOTE, SENSOR, HOME and ZIGBEE modes, which are now one: ISM.
    /// What only they had is gone after the next save.
    fn from_old_modes(&mut self, file: &Value) {
        // who covered numbers in one of them doesn't want to see them here
        self.ism.cover |= ["remote", "sensor", "home", "zigbee"].iter().any(|k| file[*k]["cover"] == true);
        // closed in one of them: go on in the same band
        self.ism.freq = match file["mode"].as_str() {
            Some("Remote") => file["remote"]["freq"].as_u64(),
            Some("Sensor") => file["sensor"]["freq"].as_u64(),
            Some("Home") => {
                self.ism.smart_home = true;
                Some(crate::home::FREQ)
            }
            _ => None,
        }
        .map_or(self.ism.freq, crate::ism::preset);
        // HOME had set the source for itself
        if let Ok(Some((rate, freq, gains))) = Option::<(u32, u64, Gains)>::deserialize(&file["home"]["restore"]) {
            self.source.sample_rate = rate;
            self.source.frequency = freq;
            gains.apply(&mut self.source);
        }
    }

    pub fn width(&self, mode: Mode) -> u32 {
        let (lo, hi) = mode.width_range();
        self.widths
            .get(mode.name())
            .copied()
            .unwrap_or(mode.default_width())
            .clamp(lo, hi)
    }
    pub fn set_width(&mut self, mode: Mode, w: u32) {
        let (lo, hi) = mode.width_range();
        self.widths.insert(mode.name().into(), w.clamp(lo, hi));
    }
    pub fn step(&self, mode: Mode) -> u32 {
        self.steps
            .get(mode.name())
            .copied()
            .unwrap_or(mode.default_step())
    }
    pub fn set_step(&mut self, mode: Mode, s: u32) {
        self.steps.insert(mode.name().into(), s);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A file saved by a version with modes and values that this one doesn't know.
    #[test]
    fn unknown_values_cost_only_themselves() {
        let mut s = Settings { mode: Mode::Pager, muted: true, dab_channel: "5A".into(), ..Default::default() };
        s.source.hackrf_lna = 16;
        s.adsb.home = Some((52.5, 4.5));
        s.set_width(Mode::Nfm, 8_000);
        s.bookmarks = vec![
            Bookmark { name: "one".into(), frequency: 100_000_000, mode: Mode::Wfm, width: 95_000, notes: String::new() },
            Bookmark { name: "two".into(), frequency: 433_920_000, mode: Mode::Nfm, width: 8_000, notes: String::new() },
        ];
        let mut v = serde_json::to_value(&s).unwrap();
        assert_eq!(Settings::read(&v.to_string()), Some((s.clone(), true)));

        v["mode"] = "Hologram".into();
        v["bookmarks"][1]["mode"] = "Hologram".into();
        v["source"]["kind"] = "Crystal".into();
        v["hologram"] = serde_json::json!({ "depth": 3 });
        let (read, complete) = Settings::read(&v.to_string()).unwrap();
        s.mode = Settings::default().mode;
        s.source.kind = Settings::default().source.kind;
        s.bookmarks.pop();
        assert_eq!((read, complete), (s, false));

        assert_eq!(Settings::read("{ half a file"), None);
        assert_eq!(Settings::read("[1, 2]"), None);
    }

    /// REMOTE, SENSOR and HOME became one mode.
    #[test]
    fn old_modes_open_as_ism() {
        let mut v = serde_json::to_value(Settings::default()).unwrap();
        v["bookmarks"] = serde_json::json!([{ "name": "gate", "frequency": 434_500_000, "mode": "Remote", "width": 1, "notes": "" }]);
        v["remote"] = serde_json::json!({ "freq": 868_350_000, "cover": true });
        v["sensor"] = serde_json::json!({ "freq": 315_000_000, "cover": false, "weather": true, "tyres": true });
        v["home"]["names"]["Tado/1"] = "valve kitchen".into();
        for (mode, freq, home) in [("Remote", 868_800_000, false), ("Sensor", 315_000_000, false), ("Home", 868_800_000, true), ("Pager", 433_920_000, false)] {
            v["mode"] = mode.into();
            let (s, complete) = Settings::read(&v.to_string()).unwrap();
            assert!(complete && s.ism.cover);
            assert_eq!((s.mode == Mode::Ism, s.ism.freq, s.ism.smart_home), (mode != "Pager", freq, home));
            assert_eq!((s.bookmarks[0].mode, s.home.names.len()), (Mode::Ism, 1));
            // once saved, nothing is taken over again
            let again = Settings::read(&serde_json::to_string(&s).unwrap());
            assert_eq!(again, Some((s, true)));
        }

        // ZIGBEE is now a band of ISM, and "Cover numbers" is the same for all bands
        let mut z = serde_json::to_value(Settings::default()).unwrap();
        z["mode"] = "Zigbee".into();
        z["zigbee"]["cover"] = true.into();
        z["zigbee"]["channel"] = 15.into();
        let (s, complete) = Settings::read(&z.to_string()).unwrap();
        assert!(complete && s.ism.cover);
        assert_eq!((s.mode, s.mode.button(), s.zigbee.channel), (Mode::Zigbee, Mode::Ism, 15));
        assert_eq!(Settings::read(&serde_json::to_string(&s).unwrap()), Some((s, true)));

        // closed in HOME, with its gains: back to those from before
        let old = Gains { rtl_agc: false, rtl_manual: true, rtl_gain: 77, amp: true, lna: 8, vga: 10 };
        v["home"]["restore"] = serde_json::json!([1_024_000, 97_300_000, old]);
        let s = Settings::read(&v.to_string()).unwrap().0;
        assert_eq!((s.source.sample_rate, s.source.frequency, Gains::of(&s.source)), (1_024_000, 97_300_000, old));
    }
}
