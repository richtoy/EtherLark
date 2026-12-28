# Etherlark User Manual

<div style="display: flex; align-items: center; flex-wrap: wrap;">
  <div style="flex: 1; min-width: 250px;">
    <p>
      Welcome to the <b>Etherlark</b> user manual. This guide will help you to
      install, configure, and effectively use the app for spectrum analysis and
      signal demodulation. Etherlark is a fork of
      <a href="https://github.com/demantz/RFAnalyzer">RF Analyzer</a> by Dennis Mantz.
    </p>
  </div>
</div>

## How It Works

New to radio? This is what happens between the antenna and your screen:

[![From the air to your screen: The antenna hears everything at once. The SDR amplifies, tunes and measures a slice of the spectrum. Its output is I/Q data, two numbers for each moment. From it the app makes the spectrum, sound, text, digital radio, network lists and measurements.](assets/how/overview.png)](./how-it-works.md)

[How It Works](./how-it-works.md) explains it step by step, without assuming
that you know anything about radio.
[How the Demodulators Work](./how-demodulators-work.md) shows for every mode how
sound, text or data come out of the numbers.

## Quick Start Tutorial (YouTube)

This video shows RF Analyzer, the app that Etherlark is based on.

<div style="text-align: center;">
  <a target="_blank" href="https://www.youtube.com/watch?v=Wa7WnWIl0Ss">
    <img src="./assets/RF Analyzer Quick Start Tutorial Thumbnail.png" style="max-width: 100%; height: auto; width: 400px; border: 2px solid #888; border-radius: 28px;" alt="YouTube Tutorial">
  </a>
</div>

## Features
- Real-time FFT & waterfall spectrum visualization
- Support for **RTL-SDR, HackRF, Airspy, Airspy HF+, HydraSDR, rtl_tcp servers,
  KiwiSDR web receivers and IQ file playback**
- Analog demodulation (AM, FM narrow and wide, LSB, USB, CW) with a squelch
  relative to the noise floor
- Adjustable SDR settings (frequency, gain, sample rate, etc.)
- Adjustable FFT settings (FFT size, averaging, peak hold, frame rate, etc.)
- Raw IQ and baseband recording and playback
- Bookmarks for Stations and Bands
  - Import from SDR# or SDR++
  - Automatically synchronize with online lists (EiBi DB, POTA & SOTA Spots)

<p float="left">
  <img src="./assets/rtlsdr_source_tab.png" width="45%" />
  <img src="./assets/rtlsdr_demodulation_tab_fm.png" width="45%" />
</p>

### Added in This Fork
- [FM stereo, RDS and a station scan](./fm-stations.md)
- [DAB+ digital radio](./dab.md)
- [Wi-Fi](./wifi.md): networks, devices and channel use, with a HackRF
- [Bluetooth and Logitech](./bluetooth.md): devices nearby and connections in
  use, with a HackRF

See [Decoders of This Fork](./decoders.md) for what each one needs.

### New in RF Analyzer 2.3
- Built-in RTL-SDR driver - no extra driver app needed
- KiwiSDR web receivers as a source, with a public receiver list and map
- Quick tune & zoom: long-press the spectrum
- True dBFS levels, automatic FFT size, smoother waterfall and much lower CPU use
- Squelch relative to the noise floor, per mode; baseband recording
- Location-aware band plans and license-free band lists
- Every USB SDR is recognized when you plug it in; optional start on plug-in and
  automatic restart after a USB dropout

### New in RF Analyzer 2.0
- Complete rework of the app in a modern language (Kotlin) and with a modern Material Design based UI
- Demodulation can run as **background service** without a foreground app
- Significant performance improvements
- Built-in context-aware help and a full offline in-app manual
- Compatible with the RTL-SDR Blog V4 and V4L

---

Refer to the [Quick Start](./quickstart.md) section for your first steps.

For information on how to install the app and connect your SDR device look into
the [Installation & Setup](./setup.md) section.

