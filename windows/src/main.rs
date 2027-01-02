//! Etherlark for Windows: a desktop port of Richard's RF Analyzer fork (spectrum/waterfall,
//! analog demodulation, FM stereo + RDS, DAB/DAB+), for RTL-SDR and HackRF.
//! License: GPL-3.0-or-later as a whole, see THIRD-PARTY-LICENSES.txt.
//!
//! Module map:
//! * `app` – the egui application object [`app::RfaApp`]: owns settings, talks to the engine,
//!   runs the DAB/FM scans, draws via `ui`.
//! * `engine` – the processing thread (source → spectrum, demodulation, audio).
//! * `dsp` – filters, resampling, demodulators, FFT. `rds` – RDS decoder.
//! * `dab` – Rust side of the native DAB+ decoder. `fmscan` – FM band scan and presets.
//! * `catv` – CATV mode: cable sweep, DVB-C/DOCSIS QAM receiver, FEC and TS tables.
//! * `adsb` – ADS-B mode: aircraft on 1090 MHz. `pager` – PAGER mode: FLEX (P2000) and POCSAG.
//! * `ais` – AIS mode: ships on 162 MHz.
//! * `remote` – ISM mode: remote controls around 433 MHz.
//! * `sensor` – ISM mode: weather stations and tyre pressure sensors.
//! * `ism` – ISM mode: the decoders of `remote`, `sensor` and `home` together, in one table.
//! * `home` – ISM mode: smart home radio at 868 MHz, Z-Wave and Tado.
//!   `decode_cli` – both without a window (--decode).
//! * `zigbee` – the Zigbee band of ISM: Philips Hue, other Zigbee and Thread at 2.4 GHz.
//! * `sonde` – BALLOON mode: the radiosondes of weather balloons, 400 to 406 MHz.
//! * `wireless` – WIFI and BT modes (crate `nativewireless/rust`). `wifi_survey` – headless Wi-Fi survey (--wifi-survey).
//!   `bt_survey` – the same for Bluetooth (--bt-survey).
//! * `source` – RTL-SDR, HackRF, rtl_tcp and IQ file inputs. `audio` – sound output.
//! * `freeze` – the last moments of the signal, for the Microscope. `explain` – takes signals apart
//!   for it, step by step; `ui::microscope` draws that. `packets` – the packets of Wi-Fi recordings.
//! * `settings` – everything persisted to settings.json. `window` – start size of the main window.
#![cfg_attr(
    all(not(debug_assertions), target_os = "windows"),
    windows_subsystem = "windows"
)]

mod adsb;
mod airband;
mod ais;
mod app;
mod audio;
mod bt_survey;
mod catv;
mod dab;
mod decode_cli;
mod dsp;
mod engine;
mod explain;
mod fmscan;
mod folders;
mod freeze;
mod home;
mod ism;
mod link;
mod measure;
mod packets;
mod pager;
mod rds;
mod remote;
mod sa;
mod receivers;
mod sensor;
mod settings;
mod slow;
mod sonde;
mod source;
mod ui;
mod wifi_survey;
mod window;
mod zigbee;

// WIFI and BT modes: the decoder thread and its tables, shared with the Android app
pub use folders::config_dir;
use rfa_wireless::worker as wireless;

// libusb (built from source by libusb1-sys) for the built-in RTL-SDR and HackRF drivers
#[cfg(feature = "static-sdr")]
use libusb1_sys as _;

/// Appends a timestamped line to %APPDATA%\\Etherlark\\etherlark.log (the release build has no
/// console, so errors would otherwise be lost). Trimmed to the last ~1 MB at startup.
pub fn log_line(line: &str) {
    use std::io::Write;
    let Some(dir) = config_dir() else { return };
    if let Ok(mut f) = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(dir.join("etherlark.log"))
    {
        let _ = writeln!(
            f,
            "{} {}",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            line
        );
    }
}

/// Which graphics interfaces wgpu may use. On Windows that is DirectX 12 alone when the PC has a
/// graphics card for it, and otherwise wgpu's primary ones (DX12 and Vulkan). With both allowed wgpu
/// loads every Vulkan driver and may pick it, and Intel's crashed the app at its start (UHD Graphics
/// 630, igvk64.dll 31.0.101.2145). So look for DX12 in an instance of its own, without Vulkan.
/// WGPU_BACKEND (dx12, vulkan, gl) overrules the choice.
fn graphics_backends() -> eframe::wgpu::Backends {
    use eframe::wgpu::{Backends, DeviceType, Instance, InstanceDescriptor};
    if let Some(chosen) = Backends::from_env() {
        return chosen;
    }
    if cfg!(windows) {
        let mut descriptor = InstanceDescriptor::new_without_display_handle();
        descriptor.backends = Backends::DX12;
        let adapters = pollster::block_on(Instance::new(descriptor).enumerate_adapters(Backends::DX12));
        // Windows always offers a software renderer (type Cpu); a card with only Vulkan is faster
        if adapters.iter().any(|a| a.get_info().device_type != DeviceType::Cpu) {
            return Backends::DX12;
        }
    }
    Backends::PRIMARY
}

/// Renderer setup, without OpenGL: by default egui-wgpu also creates an OpenGL instance as a
/// fallback; tearing that down on exit sometimes panicked inside wgpu-hal (gles/wgl.rs, "The
/// operation completed successfully"), so the app exited with code 101 after its settings were
/// saved. WGPU_BACKEND=gl still selects OpenGL on a machine that needs it.
fn gpu_options() -> eframe::egui_wgpu::WgpuConfiguration {
    use eframe::egui_wgpu::{WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
    let mut setup = WgpuSetupCreateNew::without_display_handle();
    setup.instance_descriptor.backends = graphics_backends();
    WgpuConfiguration {
        wgpu_setup: WgpuSetup::CreateNew(setup),
        ..Default::default()
    }
}

fn main() -> eframe::Result<()> {
    // headless commands (--catv-sweep, --catv-lock …, --wifi-survey, --bt-survey, --decode): run and exit, no window
    let args: Vec<String> = std::env::args().collect();
    if catv::cli::run(&args) || wifi_survey::run(&args) || bt_survey::run(&args) || decode_cli::run(&args) {
        return Ok(());
    }
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_title("Etherlark")
            // only until `window::fit_to_monitor` adapts both to the monitor, before the first frame
            .with_inner_size(window::PREFERRED)
            .with_min_inner_size(window::PREFERRED_MIN)
            .with_icon(app::icon()),
        // eframe saved a minimized window as 0x0 at (-32000,-32000) and then panicked on every start;
        // always open at the default size instead
        persist_window: false,
        wgpu_options: gpu_options(),
        ..Default::default()
    };
    eframe::run_native(
        "Etherlark",
        options,
        Box::new(|cc| {
            if let Some(w) = cc.winit_window() {
                window::fit_to_monitor(w);
            }
            Ok(Box::new(app::RfaApp::new(cc)))
        }),
    )
}
