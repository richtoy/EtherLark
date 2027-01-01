# Privacy

[Manual contents](../index.md)

*Last updated: December 30, 2026*

This page is about Etherlark for Android and Windows, as built from
[github.com/richtoy/Etherlark](https://github.com/richtoy/Etherlark). Etherlark is a hobby
project, maintained by [richtoy](https://github.com/richtoy) on GitHub.

**In short:** Etherlark has no accounts, advertising, analytics or crash reporting, and sends
nothing to its maintainer. What it receives and saves stays on your device, apart from the backups
and connections described below.

RF Analyzer, the app that Etherlark is based on, has its
[own privacy policy](https://demantz.github.io/RFAnalyzer/legal/privacy.html). It does not cover
Etherlark.

## What the Android App Saves

- Settings, bookmarks, station lists, recordings and decoded data. The networks and devices in
  the Wi-Fi and Bluetooth views are not saved.
- The FM and DAB+ stations it found, and two small log files about those scans.
- A general log file, only while you turn logging on. It can contain file names, server addresses
  and bookmarks.

Uninstalling the app, or clearing its storage in Android's settings, deletes all of this from the
device. Files you saved or shared elsewhere stay there.

**Backups.** If backups are turned on in Android, your Google account's device backup includes the
settings, bookmarks, and names and frequencies of recordings. Left out are your location, the
KiwiSDR password, the recordings themselves, decoded data, the FM and DAB+ stations found, and all
log files. After restoring such a backup, scan again to find the stations. When you move directly
from an old phone to a new one, Android copies everything.

**Location.** The app estimates your country on the device, to choose band plans and station lists.
You can also choose a country, enter a grid locator, or allow the approximate device location (to
about 2 km). The app does not send your location anywhere. A map does show its server which area
you look at.

## What the Windows App Saves

- Settings, bookmarks, the FM and DAB+ stations it found, and log files about scans and errors, in
  `%APPDATA%\Etherlark`. If you used the app before it was called Etherlark, the old folder
  `%APPDATA%\RFAnalyzer` is still there too.
- In the same settings, if you enter them: your own position (for the maps of aircraft, ships
  and weather balloons, and the airband list), airband stations you add, and names you give to smart home and Zigbee devices.
- Devices that you hide in the ISM mode: their type, the day, and a short check value that
  thousands of numbers share, but not their number, code or address.
- When it last heard each airband station, and how strong.
- Recordings, by default in `Etherlark recordings` in your user folder, and files you export.

The aircraft, ships, weather balloons, pager messages, smart home packets, remotes, sensors, and Wi-Fi and Bluetooth devices it receives are
not saved.

To remove all of it, delete those folders and your exported files.

## Recordings Can Contain Other People's Data

A raw recording holds everything that was on the air. A recording of Wi-Fi or Bluetooth contains
the names and addresses of devices nearby, and one of a pager network contains the messages. Think about that before you share one.

## Internet Connections

Each server below sees your IP address and what is requested, and has its own privacy policy.

**Android:**

- SDR servers that you connect to: rtl_tcp servers and KiwiSDR receivers. A KiwiSDR's operator can
  see the frequency you listen to, and that you use Etherlark. The public KiwiSDR list comes from
  kiwisdr.com.
- Map tiles from OpenFreeMap (openfreemap.org), for the area you view
- The digital station list from demantz.github.io (GitHub Pages). It is updated about once a week
  by itself, unless you turn that off.
- If you use them: the station lists of EiBi (afu-base.de), POTA (pota.app) and SOTA (sota.org.uk)
- Google's time servers (time.android.com, time.google.com), when the clock is corrected for FT8

**Windows:**

- An rtl_tcp server, if you choose one as the source
- An [ADF Lab](https://github.com/richtoy/esp32-adf4351-lab) transmitter on your own network, if you
  turn on that link in LAB mode

Links that you open, such as the video, the Windows guide or the donation pages, open in your browser. The manual
inside the Android app loads nothing from the internet.

## Changes

If Etherlark starts to handle data differently, this page is updated, with a new date at the top.
