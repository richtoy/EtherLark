# Etherlark

**Etherlark** shows what is in the air around you, with a USB radio (SDR) such as
an RTL-SDR or HackRF: FM, digital radio, Wi-Fi, Bluetooth and more. It runs on
**Windows** and **Android**, and shows the live spectrum and waterfall, plays
and records signals, and decodes them.

<p align="center"><img src="docs/assets/logo.png" width="160" alt="The Etherlark icon: a lark climbing over a rising spectrum"></p>

## This Fork

Etherlark is a fork of [RF Analyzer by Dennis Mantz](https://github.com/demantz/RFAnalyzer), and is not
connected with it: please don't report its problems to Dennis. It adds decoders that run inside the app, and a **Windows version**. None of this is in RF Analyzer
from Google Play or F-Droid: to use it, [build it from source](#building-from-source).

| Added | What it shows | Receiver | Android | Windows |
|---|---|---|:-:|:-:|
| [FM stereo, RDS and station scan](docs/fm-stations.md) | Stereo sound, station names and radio text, a list of all stations in range | RTL-SDR, HackRF and others | ✓ | ✓ |
| [DAB+ digital radio](docs/dab.md) | Stations with text and pictures, reception quality, transmitters | RTL-SDR, HackRF and others | ✓ | ✓ |
| [Wi-Fi](docs/wifi.md) | Networks, devices and how busy each channel is, 2.4 and 5 GHz | HackRF | ✓ | ✓ |
| [Bluetooth](docs/bluetooth.md) | Devices nearby, Low Energy connections in use, classic connections | HackRF | ✓ | ✓ |
| [Logitech mice and keyboards](docs/bluetooth.md#which-view-do-i-need) | Unifying (orange star) and Logi Bolt (green logo) | HackRF | ✓ | ✓ |
| [Cable TV](windows/README.md#catv-mode-hackrf-cable-tv) | DVB-C channels, signal quality, station lists, cable radio | HackRF | | ✓ |
| [Spectrum analyser](windows/README.md#sa-mode-spectrum-analyser) | Wide sweeps, markers, traces, limit lines | RTL-SDR, HackRF | | ✓ |
| [Test signals](windows/README.md#lab-mode-test-signals) and [measurements](windows/README.md#measure-tab) | FSK, ASK, OOK and Morse from the [ADF Lab](https://github.com/richtoy/esp32-adf4351-lab) transmitter | RTL-SDR, HackRF | | ✓ |

**New to radio?** [How it works](docs/how-it-works.md) explains everything from the antenna to the
screen in pictures, and [how the demodulators work](docs/how-demodulators-work.md) shows each mode
step by step.

**Start here:** [Decoders of this fork](docs/decoders.md) for the phone, or the
[Windows guide](windows/README.md) for the PC.

The decoders only receive. They show technical details of the signals, not the contents of
encrypted packets.

**The name** comes from "the ether", an old word for the airwaves, and from *The Lark Ascending* by
Ralph Vaughan Williams.

**Made with AI:** [how this fork was made](docs/how-it-was-made.md), with an estimate of the time it
took and of the work it would have been without AI.

<p align="center">
  <a href="docs/how-it-works.md"><img src="docs/assets/how/overview.png" width="560" alt="From the antenna through the SDR and its I/Q data to the spectrum, sound, text and lists on the screen"></a>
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

- HackRF (via [libhackrf](https://github.com/greatscottgadgets/hackrf/tree/master/host/libhackrf))
- RTL-SDR dongles (via [rtl-sdr driver](http://sdr.osmocom.org/trac/wiki/rtl-sdr))
- Airspy (via [libairspy](https://github.com/airspy/airspyone_host/tree/master/libairspy))
- Airspy HF+ (via [libairspyhf](https://github.com/airspy/airspyhf/tree/master/libairspyhf))
- HydraSDR (via [libhydrasdr](https://github.com/hydrasdr/rfone_host/tree/main/libhydrasdr))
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
git clone --recursive https://github.com/richtoy/RFAnalyzer.git
cd RFAnalyzer
rustup target add aarch64-linux-android
./gradlew assembleFossDebug
```

In an existing clone, `git submodule update --init` fetches `ipc/`. Besides the
Android SDK and NDK, the build needs [MkDocs](https://www.mkdocs.org/) with the
Material theme (`pip install mkdocs-material`): it turns `docs/` into the
built-in user manual. The Wi-Fi and Bluetooth decoders are written in Rust, so
this fork also needs [Rust](https://rustup.rs) with the Android target shown
above. Both apps share these decoders
([`nativewireless/rust`](nativewireless/rust/src/lib.rs)).

The Windows app has its own [building instructions](windows/README.md#building).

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

