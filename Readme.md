# Etherlark

**Etherlark** shows what is in the air around you, with a USB radio (SDR) such as
an RTL-SDR or HackRF: FM, digital radio, Wi-Fi, Bluetooth and more. It runs on
**Windows** and **Android**, and shows the live spectrum and waterfall, plays
and records signals, and decodes them.

**No radio yet?** You can still look inside the signals. The
[Microscope](windows/README.md#microscope-inside-a-signal) in the Windows app has built-in examples,
from FM and DAB+ to Wi-Fi, aircraft and weather balloons, and takes each one apart step by step.
Version 1.0.1 has only the Wi-Fi example. For the others, [build the app](windows/README.md#building)
or wait for the next version.

<p align="center"><a href="docs/assets/logo.png"><img src="docs/assets/logo.png" width="160" alt="The Etherlark icon: a lark climbing over a rising spectrum"></a></p>

## How It Started

I retired four years ago, and wanted to see how far AI had come since then. So in November 2026 I
forked [RF Analyzer](https://github.com/demantz/RFAnalyzer), an Android app by Dennis Mantz, and asked
an AI assistant, [Claude](https://claude.com/claude-code), to add two things I missed: RDS and DAB+
digital radio. Both were working on my phone within a day.

Then I asked for a Windows app that did the same, and the rest came afterwards. I choose what to
build, connect the radios and antennas, and test on the air. Claude writes the code. It has been quite
an eye opener.

I also asked other AI assistants to review the work. Mistral's Vibe suggested a list of corrections.
Claude tested each one: some led to small improvements, and others turned out to be mistaken. ChatGPT
read the documentation and the Wi-Fi and Bluetooth decoders. It found them well structured and well
documented, and advised more tests with recorded signals. Microsoft Copilot stopped partway, but left
41 findings. Claude checked them against the code: 23 were right, and 11 of those called for a change.

| When | What happened |
|---|---|
| 25-26 November 2026 | The fork is made. FM stereo, RDS and DAB+ work on the phone, and the Windows app is started. |
| 27-28 November | The Windows app receives the same stations. Both apps can scan for FM stations. |
| 1-5 December | Windows gets test signals, a spectrum analyser, and the first Wi-Fi and Bluetooth decoding. |
| 11-23 December | Cable TV, and better DAB+ reception. |
| 24-26 December | Wi-Fi and Bluetooth improve and come to Android, with Logitech mice and keyboards. |
| 27-28 December | The fork becomes Etherlark, with a guide in pictures. Aircraft, pagers and the Microscope are added, and version 1.0 for Windows is released. |
| 30-31 December | Airband, remote controls, weather and tyre sensors, smart home radio and very slow signals. |
| 1-2 January 2027 | The Microscope opens every mode. Ships, Zigbee and weather balloons are added, and the first live balloons are received. |

*Richard*

[How this fork was made](docs/how-it-was-made.md) estimates the time it took, and the work it would
have been without AI.

## This Fork

Etherlark is a fork of [RF Analyzer by Dennis Mantz](https://github.com/demantz/RFAnalyzer), and is not
connected with it: please don't report its problems to Dennis. It adds decoders that run inside the app, and a **Windows version**. None of this is in RF Analyzer
from Google Play or F-Droid.

- **Windows:** [download the latest version](https://github.com/richtoy/Etherlark/releases/latest).
  This page describes the newest source code. What isn't in the download yet is listed in the
  [Windows guide](windows/README.md#running).
- **Android:** [build it from source](#building-from-source).

| Added | Android | Windows |
|---|:-:|:-:|
| [FM stereo, station names (RDS) and station scan](docs/fm-stations.md) | ✓ | ✓ |
| [DAB+ digital radio](docs/dab.md) | ✓ | ✓ |
| [Wi-Fi](docs/wifi.md): networks, devices, busy channels | ✓ | ✓ |
| [Bluetooth](docs/bluetooth.md), with [Logitech mice and keyboards](docs/bluetooth.md#which-view-do-i-need) | ✓ | ✓ |
| [Aircraft (ADS-B)](windows/README.md#ads-b-mode-aircraft), [pagers (FLEX, POCSAG)](windows/README.md#pager-mode-flex-and-pocsag) | | ✓ |
| [Ships (AIS)](windows/README.md#ais-mode-ships) on a map, near the coast or a harbour | | ✓ |
| [Weather balloons](windows/README.md#balloon-mode-weather-balloons) (radiosondes): position, height, temperature, humidity and wind, on a map | | ✓ |
| [Airband list](windows/README.md#airband-list-air-stations-around-you): air stations around you, marked when heard | | ✓ |
| [Remote controls at 433 MHz (gates, blinds, sockets)](windows/README.md#remote-controls) | | ✓ |
| [Weather stations and tyre pressure sensors](windows/README.md#weather-stations-and-tyre-sensors) | | ✓ |
| [Smart home radio at 868 MHz (Z-Wave, Tado)](windows/README.md#smart-home-radio-at-868-mhz) | | ✓ |
| [Philips Hue and other Zigbee smart homes, and Thread](windows/README.md#zigbee-and-philips-hue-hackrf): who talks to whom | | ✓ |
| [Remotes, sensors and smart home in one table](windows/README.md#ism-mode-remotes-sensors-and-smart-home), with filters | | ✓ |
| [Very slow signals](windows/README.md#slow-mode-very-slow-signals): fine waterfall, phase and frequency over time, [eye patterns](docs/advanced.md#eye-patterns) | | ✓ |
| [Cable TV](windows/README.md#catv-mode-hackrf-cable-tv), [spectrum analyser](windows/README.md#sa-mode-spectrum-analyser), [test signals](windows/README.md#lab-mode-test-signals) | | ✓ |
| [Microscope](windows/README.md#microscope-inside-a-signal): any signal taken apart, step by step | | ✓ |

FM, DAB+, aircraft, ships, airband, pagers, remote controls, weather and tyre sensors, and smart home radio work with an RTL-SDR. Wi-Fi, Bluetooth and cable TV need a HackRF.
[Decoders of this fork](docs/decoders.md) lists what each one shows and which receiver it needs.

**New to radio?** [How it works](docs/how-it-works.md) explains everything from the antenna to the
screen in pictures, and [how the demodulators work](docs/how-demodulators-work.md) shows each mode
step by step. [Typical antennas](docs/antennas.md) shows what to connect for each kind of signal.

**Start here:** [Decoders of this fork](docs/decoders.md) for the phone, or the
[Windows guide](windows/README.md) for the PC. The guide is also in the Windows app's ⚙ menu, and the
phone's manual is built into the Android app.

The decoders only receive. They show technical details of the signals, not the contents of
encrypted packets.

**The name** comes from "the ether", an old word for the airwaves, and from *The Lark Ascending* by
Ralph Vaughan Williams.

<p align="center">
  <a href="docs/assets/how/overview.png"><img src="docs/assets/how/overview.png" width="560" alt="From the antenna through the SDR and its I/Q data to the spectrum, sound, text and lists on the screen"></a>
</p>

## About the Android App

Whether you're a radio hobbyist, ham operator, or just curious about what's
flying through the airwaves, Etherlark makes exploring the RF world from your
phone both practical and fun.

---

## Features

- Real-time **FFT and waterfall display** with scroll and pinch-to-zoom
- Audio demodulation: **CW**, **AM**, **nFM**, **wFM**, **LSB**, **USB**
- In this fork: **FM stereo and RDS**, **DAB+**, **Wi-Fi**, **Bluetooth** and **Logitech**
  decoders (see [above](#this-fork))
- Record raw IQ data
- Comprehensive Bookmark Manager for Stations (Frequencies) and Bands
- Download and Synchronize EiBi Shortwave Radio Database, POTA & SOTA Spots
- Modern and dynamic UI with a bottom (or side) drawer for full control
- Adjustable Settings such as averaging, peak hold, FFT size, color maps, color
  theme, screen orientation and more
- Documentation (user manual) and context-aware help system in the app

---

## Supported Devices

The Windows app works with the HackRF, RTL-SDR, rtl_tcp servers, public Web-888 and KiwiSDR web receivers, and files. The Android app
supports all of these:

- HackRF (via [libhackrf](https://github.com/greatscottgadgets/hackrf/tree/master/host/libhackrf))
- RTL-SDR dongles (via [rtl-sdr driver](http://sdr.osmocom.org/trac/wiki/rtl-sdr))
- Airspy (via [libairspy](https://github.com/airspy/airspyone_host/tree/master/libairspy))
- Airspy HF+ (via [libairspyhf](https://github.com/airspy/airspyhf/tree/master/libairspyhf))
- HydraSDR (via [libhydrasdr](https://github.com/hydrasdr/rfone_host/tree/main/libhydrasdr))
- rtl_tcp servers and public KiwiSDR web receivers, over the network
- File input (from previously recorded IQ files or external sources)

> *Note*: Proper USB OTG support and a reliable cable/hub may be necessary for some setups.

---

## Manual

**Video tutorial** for RF Analyzer, the app that Etherlark is based on:

<div style="text-align: center;">
  <a target="_blank" href="https://www.youtube.com/watch?v=Wa7WnWIl0Ss">
    <img src="./docs/assets/RF Analyzer Quick Start Tutorial Thumbnail.png" style="max-width: 100%; height: auto; width: 400px; border: 2px solid #888; border-radius: 28px;" alt="YouTube Tutorial">
  </a>
</div>

The full **user manual** of this fork is in the [`docs/`](docs/index.md) folder, and inside the app
as offline help. The original app's manual is online, without the decoders of this fork:

[**Read the original RF Analyzer Manual**](https://demantz.github.io/RFAnalyzer/)

Topics include:

- Quick Start & Setup
- User Interface & Controls
- SDR & FFT Configuration
- Demodulation Modes
- [Decoders of this fork](docs/decoders.md)
- Bookmark Manager
- Signal Identification Tips
- Recording & Playback
- Advanced SDR Topics (dB, FFT theory, ham radio...)

---

## Supporting the Original App

Etherlark would not exist without RF Analyzer, which **Dennis Mantz** (DM4NTZ)
develops in his spare time. If you enjoy Etherlark, please support him:

- Buy [RF Analyzer on Google Play](https://play.google.com/store/apps/details?id=com.mantz_it.rfanalyzer).
  It has a free trial, but not the decoders of this fork.
- Donate through [Ko-fi](https://ko-fi.com/T6T11M88LK),
  [Liberapay](https://liberapay.com/DM4NTZ/donate) or [PayPal](https://paypal.me/dennismantz).

The people Dennis thanks for their help with RF Analyzer are named in
[its readme](https://github.com/demantz/RFAnalyzer#acknowledgments).

## Building from Source

The `ipc/` folder is a git submodule,
[rfanalyzer_ipc](https://github.com/demantz/rfanalyzer_ipc) (MIT): the interface
to the digital extension; this fork uses
[its own copy](https://github.com/richtoy/rfanalyzer_ipc). Clone with it and
build the F-Droid flavor:

```bash
git clone --recursive https://github.com/richtoy/Etherlark.git
cd Etherlark
rustup target add aarch64-linux-android
./gradlew assembleFossDebug
```

In an existing clone, `git submodule update --init` fetches `ipc/`. Besides the
Android SDK and NDK, the build needs [MkDocs](https://www.mkdocs.org/) with the
Material theme (`pip install mkdocs-material`): it turns `docs/` into the
built-in user manual. The build stops if MkDocs is missing; `-PwithoutManual`
builds the app without the manual, for example to run the unit tests. The Wi-Fi
and Bluetooth decoders are written in Rust, so this fork also needs
[Rust](https://rustup.rs) with the Android target shown above. Both apps share
these decoders ([`nativewireless/rust`](nativewireless/rust/src/lib.rs)).

The Windows app has its own [building instructions](windows/README.md#building).

On a Windows PC, `build-all.cmd` updates the clone to the latest `master` and
builds both apps into `out\`; `build-windows.cmd` and `build-android.cmd` build
one of them. [`tools/build.ps1`](tools/build.ps1) lists the options and the
programs they expect.

## License

This software is free software; you can redistribute it and/or
modify it under the terms of the GNU General Public
License as published by the Free Software Foundation; either
version 2 of the License, or (at your option) any later version (`COPYING`).

Some files are derived from other projects and carry their licenses, so the app as a whole is
distributed under the GPL version 3 or later:

- `dsp/FirFilter.kt`, `ComplexFirFilter.kt`, `RationalResampler.kt`, `WindowFunctions.kt` and
  `nativedsp/src/main/cpp/rational_resampler.c`: derived from GNU Radio, GPL version 3 or later
  (`LICENSES/GPL-3.0.txt`).
- `digiext/rds/Tmc.kt` and the TMC tables in `app/src/main/resources/rds/`: derived from RDS
  Surveyor, LGPL version 3 or later (`LICENSES/LGPL-3.0.txt`).

- `nativedab/src/main/cpp/dab/` (this fork's DAB+ decoder): dab-cmdline by Jan van Katwijk, GPL
  version 2 or later; its fire code checker comes from GNU Radio, GPL version 3 or later. With it:
  FAAD2, GPL version 2 or later (code from FAAD2 is copyright (c) Nero AG, www.nero.com), and
  KISS FFT, BSD license.

The bundled libraries keep their own licenses (in their folders and in the app's About screen).
Those added by this fork are listed in full in
[`docs/legal/third-party.md`](docs/legal/third-party.md) for the Android app and in
[`windows/THIRD-PARTY-LICENSES.txt`](windows/THIRD-PARTY-LICENSES.txt) for the Windows app.

Principal author of RF Analyzer: Dennis Mantz

The following assets of RF Analyzer are NOT covered by the GPL and remain the exclusive
property of the original author:

- Application name
- Logo and app icon
- Any other branding elements (including but not limited to promotional images
  and screenshots)

You may not use the original name, logo, or other branding elements of this
project in modified versions of the app without prior written permission from
the copyright holder.

For more license information see the about section inside the app or in the
user manual.

