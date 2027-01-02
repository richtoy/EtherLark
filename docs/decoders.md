# Decoders of This Fork

[Manual contents](./index.md)

Etherlark, a fork of RF Analyzer, adds decoders that run inside the app. They need no
extension, no account and no internet connection, and they only receive.

| Decoder | What it shows | Receiver | Android | Windows |
|---|---|---|:-:|:-:|
| [FM stereo, RDS and station scan](./fm-stations.md) | Stereo sound, station names, radio text, a list of all stations in range | RTL-SDR, HackRF or another SDR that covers 87.5-108 MHz | yes | yes |
| [DAB+ digital radio](./dab.md) | Radio stations with text and pictures, reception quality, transmitters | RTL-SDR, HackRF or another SDR that covers 174-240 MHz at 2.048 MSps or more | yes | yes |
| [Wi-Fi](./wifi.md) | Networks, devices and how busy each channel is, at 2.4 and 5 GHz | HackRF | yes | yes |
| [Bluetooth Low Energy](./bluetooth.md#low-energy) | Devices that announce themselves | HackRF | yes | yes |
| [Bluetooth connections](./bluetooth.md#connections) | Low Energy devices in use, also Logi Bolt mice and keyboards (green logo) | HackRF | yes | yes |
| [Classic Bluetooth](./bluetooth.md#classic) | Headphones, car kits and other classic connections | HackRF | yes | yes |
| [Logitech Unifying](./bluetooth.md#logitech) | Older Logitech mice and keyboards (orange star) | HackRF | yes | yes |
| [Cable TV](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#catv-mode-hackrf-cable-tv) | DVB-C channels, signal quality, station lists, cable radio | HackRF | | yes |
| [Aircraft (ADS-B)](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#ads-b-mode-aircraft) | Position, height, speed and call sign of aircraft, on a map | RTL-SDR, HackRF | | yes |
| [Ships (AIS)](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#ais-mode-ships) | Position, speed, course, name and destination of ships, on a map | RTL-SDR, HackRF | | yes |
| [Weather balloons](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#balloon-mode-weather-balloons) | Position, height, temperature, humidity and wind of radiosondes, on a map | RTL-SDR, HackRF | | yes |
| [Airband list](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#airband-list-air-stations-around-you) | Towers, approach and area control around you by name, marked when heard | RTL-SDR, HackRF | | yes |
| [Pagers (FLEX, POCSAG)](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#pager-mode-flex-and-pocsag) | Pager messages, such as the Dutch P2000 network | RTL-SDR, HackRF | | yes |
| [Remote controls](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#remote-controls) | Type, button and code of remotes for gates, blinds, sockets and more, mostly at 433 MHz | RTL-SDR, HackRF | | yes |
| [Weather stations and tyre sensors](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#weather-stations-and-tyre-sensors) | Temperature, humidity, wind, rain and more from weather sensors, and the pressure of tyres, at 433, 868 and 315 MHz | RTL-SDR, HackRF | | yes |
| [Smart home radio (Z-Wave, Tado)](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#smart-home-radio-at-868-mhz) | Which devices talk at 868 MHz, when and to whom; not what they say | RTL-SDR, HackRF | | yes |
| [Zigbee (Philips Hue) and Thread](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#zigbee-and-philips-hue-hackrf) | Networks, lamps, switches and sensors at 2.4 GHz: which talk, when and to whom; not what they say | HackRF | | yes |
| [Remotes, sensors and smart home together](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#ism-mode-remotes-sensors-and-smart-home) | Everything at 433 or 868 MHz in one table; hide what you don't want to see | RTL-SDR, HackRF | | yes |
| [Slow signals](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#slow-mode-very-slow-signals) | Fine waterfall, phase, frequency and [eye patterns](./advanced.md#eye-patterns) of signals with symbols of a second to minutes; no decoding | RTL-SDR, HackRF, web receiver | | yes |
| [Spectrum analyser](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#sa-mode-spectrum-analyser) | Wide sweeps, markers, traces, limit lines | RTL-SDR, HackRF | | yes |
| [Test signals](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#lab-mode-test-signals) and [measurements](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#measure-tab) | FSK, ASK, OOK and Morse from the [ADF Lab](https://github.com/richtoy/esp32-adf4351-lab) transmitter | RTL-SDR, HackRF | | yes |
| [Microscope](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#microscope-inside-a-signal) | Any signal taken apart step by step, from a built-in example or what you are receiving | none for the examples | | yes |

The modes for Windows only need a larger screen than a phone's. [Only on the
PC](./windows-modes.md) shows what they look like, and the
[Windows guide](https://github.com/richtoy/Etherlark/blob/master/windows/README.md) describes them in full.

How most of them get their message out of the received signal is shown in
[How the Demodulators Work](./how-demodulators-work.md). Who wrote them, and how
much work it was, is in [How This Fork Was Made](./how-it-was-made.md).

The pages here describe the Android app. The Windows app shows the same
information, arranged for a large screen, and a few labels differ: **Clear** is
called **Reset** there, and **Channel use** is **Channel occupancy**. The Wi-Fi
threshold starts at 6 dB there for both bands.

RF Analyzer from Google Play or F-Droid does not have these decoders. The Windows
app can be [downloaded](https://github.com/richtoy/Etherlark/releases/latest). For
the phone, build Etherlark: see
[Building from Source](https://github.com/richtoy/Etherlark#building-from-source).
Other digital modes on the phone (RTTY, FT8, ADS-B, POCSAG, LoRa and so on)
belong to the author's own Digital Extension on Google Play, which does not work
with this fork. The aircraft, ship, weather balloon, pager, and ISM (remotes, sensors, smart home, Zigbee) modes of the Windows app are separate
work and contain nothing from that extension.

---

## What You Need

- **FM and DAB+** work with an ordinary RTL-SDR.
- **Wi-Fi and Bluetooth** need a **HackRF**, because a whole 20 MHz of the band
  is received at once. RTL-SDRs neither reach 2.4 GHz nor receive that much.
- **Antenna**: use one made for the band. An FM or DAB antenna hears little at
  2.4 GHz, and a 2.4 GHz antenna is weak at 5 GHz. [Typical Antennas](./antennas.md)
  shows one for each kind of signal.
- **Phone**: Wi-Fi and Bluetooth need a 64-bit ARM phone (nearly all phones of
  the last years). They are hard work for the processor, so the phone gets warm
  and the battery drains faster.

---

## Selecting a Decoder

1. Choose your SDR in the [SDR Source tab](./sdr-source.md) and press **Start**.
2. Open the [Demodulation tab](./demodulation.md) and tap the **Demodulation
   Mode** button.
3. Pick **FM (wide)**, **DAB+**, **WiFi** or **Bluetooth**.

For Wi-Fi and Bluetooth, the app sets the frequency and the sample rate. It
remembers gains for these modes and goes back to your earlier settings when you
leave them.

### Good starting gains

| Mode | HackRF | RTL-SDR |
|---|---|---|
| FM | amp on, LNA 24 dB, VGA 30 dB | 20-28 dB |
| DAB+ | amp on, LNA 24 dB, VGA 40 dB | AGC off, 30-40 dB |
| Wi-Fi and Bluetooth | amp on, LNA 32 dB, VGA 20 dB | not possible |

More gain is not always better: too much overloads the receiver, and weak
signals disappear. These values come from measurements at one place, so adjust
them to your antenna.

---

## Reading the Numbers

- **Signal over the noise (SNR)**, in dB, tells how far a signal rises above
  the background. It says more about reception than the level alone.
- **Decoder load** is the share of one processor core that the decoder uses.
  Near 100 % the device can't keep up.
- **Blocks lost** counts pieces of the reception that were skipped because the
  device was too slow. It should stay at 0.

---

## Privacy

Wi-Fi and Bluetooth lists contain names and addresses of other people's
devices. Keep screenshots and recordings to yourself, or make those parts
unreadable first. The decoders show technical details of the signals, such as
the kind of packet, its length and its strength. They do not show what is sent
inside encrypted packets, what is typed or how a mouse moves. The rules for
receiving radio signals differ from country to country.
