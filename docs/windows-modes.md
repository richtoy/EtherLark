# Only on the PC

[Manual contents](./index.md)

The modes on this page are in the [Windows app](https://github.com/richtoy/Etherlark/blob/master/windows/README.md) and
**not in the Android app**. They show maps, wide tables and several graphs side by
side, which are hard to use on a screen as small as a phone's.

This page shows what each one does. The titles in the table lead to the sections
below, and each section links to the full description on GitHub.
[Decoders of This Fork](./decoders.md) has a table of what each app can do, and
[Typical Antennas](./antennas.md) shows which antenna fits which signal.

| Mode | What it shows |
|---|---|
| [Aircraft](#aircraft) | Aircraft on a map |
| [Ships](#ships) | Ships on a map |
| [Weather Balloons](#weather-balloons) | Weather balloons on a map, and what they measure |
| [Airband List](#airband-list) | Air stations around you by name |
| [Pagers](#pagers) | Pager messages |
| [Remote Controls](#remotes-sensors-and-smart-home) | Remotes for gates, blinds and sockets, mostly at 433 MHz |
| [Weather and Tyre Sensors](#remotes-sensors-and-smart-home) | Weather stations and tyre pressure sensors nearby |
| [Smart Home Radio](#remotes-sensors-and-smart-home) | Tado and Z-Wave devices at 868 MHz |
| [Remotes, Sensors and Smart Home Together](#remotes-sensors-and-smart-home) | The three above in one table, with filters |
| [Zigbee and Philips Hue](#zigbee-and-philips-hue) | Smart lamps, switches and sensors at 2.4 GHz |
| [Slow Signals](#slow-signals) | Signals with symbols of a second to minutes |
| [Cable TV](#cable-tv) | Channels, quality and radio stations on a TV cable |
| [Spectrum Analyser](#spectrum-analyser) | Wide sweeps, markers, limit lines |
| [Test Signals](#test-signals) | FSK, ASK, OOK and Morse, and their quality |
| [Measurements](#measurements) | Frequency, noise, bandwidth, hopping |
| [Microscope](#microscope) | Any signal, step by step |

The Windows app can be
[downloaded](https://github.com/richtoy/Etherlark/releases/latest). The newest modes
may not be in the download yet: the
[Windows guide](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#running) lists which.

---

## Aircraft

Aircraft send their position, height, speed and call sign once or twice a second.
The app shows them on a map and in a table.

**Receiver:** RTL-SDR or HackRF. [Full description](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#ads-b-mode-aircraft)

[![The map with made-up aircraft, and the table with their height and speed](assets/windows/rfa-adsb.jpg)](assets/windows/rfa-adsb.jpg)

*The aircraft in this picture are made up.*

---

## Ships

Ships send their position, speed, course, name and destination. The app shows them
on a map and in a table, with the coast stations, buoys and emergency beacons that
use the same system. It works near the coast, a harbour or a river.

**Receiver:** RTL-SDR or HackRF. [Full description](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#ais-mode-ships)

[![The map with made-up ships, and the table with their speed and destination](assets/windows/rfa-ais.jpg)](assets/windows/rfa-ais.jpg)

*The ships in this picture are made up.*

---

## Weather Balloons

Weather services let balloons go up twice a day. The instrument below each one measures the
air up to 35 km high and sends what it finds at 400 to 406 MHz. The app shows the flight on
a map, with the height, temperature, humidity and wind.

**Receiver:** RTL-SDR or HackRF. [Full description](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#balloon-mode-weather-balloons)

[![The map with a real balloon, the table, and what it measured](assets/windows/rfa-balloon.jpg)](assets/windows/rfa-balloon.jpg)

*A balloon from Beauvechain in Belgium, received in the night of 2 January 2027.*

---

## Airband List

Lists the towers, approach units and area control sectors around you by name, and
marks the ones on which it heard a signal. One click tunes to a station.

**Receiver:** RTL-SDR or HackRF. [Full description](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#airband-list-air-stations-around-you)

[![The airband list around Schiphol, with test signals](assets/windows/rfa-airband.jpg)](assets/windows/rfa-airband.jpg)

The signals in this picture are test signals. On the phone, you can listen to the
same stations in [AM](./demodulation.md) if you know the frequency.

---

## Pagers

Shows the messages of pager networks (FLEX and POCSAG), such as the Dutch P2000
network.

**Receiver:** RTL-SDR or HackRF. [Full description](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#pager-mode-flex-and-pocsag)

[![Pager messages, with the texts covered](assets/windows/rfa-pager.jpg)](assets/windows/rfa-pager.jpg)

*The messages in this picture are made up, and covered.*

---

## Remotes, Sensors and Smart Home

Shows everything it knows in one short-range band, in one table. Hide what you don't want to
see: a whole group, a type, or a single device such as the neighbour's weather station. The
app remembers what is hidden. It only receives.

- **Remote controls:** type, button, serial number and code of about 70 types, for gates,
  garage doors, blinds, sockets, doorbells and alarms, at 433, 868, 315 and 390 MHz. It
  doesn't decrypt rolling codes. With a HackRF it also reads the 2.4 GHz remote of Lalumi
  (Brilliant) lamps.
- **Weather and tyre sensors:** temperature, humidity, wind, rain and more, and the pressure
  in car tyres. It knows about 100 weather sensors and 40 types of tyre sensor.
- **Smart home:** which Tado and Z-Wave devices talk at 868 MHz, when, to whom and how
  strong they are. It doesn't show what they say.

**Receiver:** RTL-SDR or HackRF. [Full description](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#ism-mode-remotes-sensors-and-smart-home)

[![The filters, the details of a tyre sensor, and the table of devices](assets/windows/rfa-ism.jpg)](assets/windows/rfa-ism.jpg)

[![Channels, time line, device table and packets of smart home devices](assets/windows/rfa-ism-smart-home.jpg)](assets/windows/rfa-ism-smart-home.jpg)

*The devices in these pictures are made up.*

---

## Zigbee and Philips Hue

Shows the smart homes that use Zigbee at 2.4 GHz, such as Philips Hue, and those that use
Thread: every network, its lamps, switches and sensors, and who talks to whom, when and how
strong. Press a dimmer and you can see its message arrive, and the lamps pass it on to each
other.

It also shows how busy each channel is with Wi-Fi, which helps to choose a better channel for
your lamps. The messages are encrypted: what they say isn't shown, and it only receives.

It is a band of its own in the same **ISM** mode as the remotes and sensors above: choose
**Zigbee** in the row of bands.

**Receiver:** HackRF. [Full description](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#zigbee-and-philips-hue-hackrf)

[![A made-up Hue network: channel use, time line, devices and packets](assets/windows/rfa-zigbee.jpg)](assets/windows/rfa-zigbee.jpg)

*The devices in this picture are made up.*

---

## Slow Signals

Shows signals that take a second or minutes for one symbol, such as time signals and
very slow Morse: a waterfall fine enough to tell hundredths of a hertz apart, and their
phase, frequency and level over time. It can follow a drifting carrier. An [eye pattern](./advanced.md#eye-patterns)
shows how well the symbols of FSK, ASK and PSK signals can be told apart. It doesn't decode them.

**Receiver:** RTL-SDR, HackRF, or a public Web-888 or KiwiSDR receiver on the internet. [Full description](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#slow-mode-very-slow-signals)

[![Fine waterfall, and phase, frequency and level over five minutes](assets/windows/rfa-slow.jpg)](assets/windows/rfa-slow.jpg)

*This signal is simulated.*

[![Eye patterns of a QPSK and a 4-FSK signal](assets/windows/rfa-slow-eye.jpg)](assets/windows/rfa-slow-eye.jpg)

*Eye patterns of two simulated signals, with two symbols per second.*

---

## Cable TV

Finds the channels on a TV cable, measures their quality, lists the stations and
plays the free radio stations.

**Receiver:** HackRF. [Full description](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#catv-mode-hackrf-cable-tv)

[![A sweep over the whole cable, with the carriers in a table](assets/windows/rfa-catv-sweep.jpg)](assets/windows/rfa-catv-sweep.jpg)

---

## Spectrum Analyser

Works like a bench spectrum analyser, with wide sweeps, markers, traces and limit
lines.

**Receiver:** RTL-SDR or HackRF. [Full description](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#sa-mode-spectrum-analyser)

[![A carrier with three traces, markers, channel power and a limit line](assets/windows/rfa-sa.jpg)](assets/windows/rfa-sa.jpg)

---

## Test Signals

Decodes FSK, ASK, OOK and Morse, and shows how clean the signal is. It goes
together with the [ADF Lab](https://github.com/richtoy/esp32-adf4351-lab)
transmitter.

**Receiver:** RTL-SDR or HackRF. [Full description](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#lab-mode-test-signals)

[![Decoding four-level FSK from the ADF Lab transmitter](assets/windows/rfa-lab-4fsk.jpg)](assets/windows/rfa-lab-4fsk.jpg)

---

## Measurements

Measures the frequency, noise, bandwidth and hopping of a signal.

**Receiver:** RTL-SDR or HackRF. [Full description](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#measure-tab)

[![The Measure tab with a signal that hops over 12 channels](assets/windows/rfa-measure-hop.jpg)](assets/windows/rfa-measure-hop.jpg)

---

## Microscope

Takes a signal apart, step by step, from the radio wave to what it says: from
a moving arrow for AM and FM to the bits of DAB+, Bluetooth or a remote control.
Every mode has a built-in example. **Freeze** opens what you are receiving.

**Receiver:** none for the examples, otherwise what the mode needs. [Full description](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#microscope-inside-a-signal)

[![Step 7 of 8: the dots of one symbol and the bits they stand for](assets/windows/rfa-microscope.jpg)](assets/windows/rfa-microscope.jpg)
