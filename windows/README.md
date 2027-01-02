# Etherlark for Windows (x64)

[Etherlark on GitHub](../Readme.md) · [Manual contents](../docs/index.md)

The desktop version of Etherlark, a fork of [RF Analyzer](https://github.com/demantz/RFAnalyzer) by
Dennis Mantz. It is written in Rust (egui). It has the
decoders of the Android app and several modes of its own. Airspy and HydraSDR receivers,
band plans and online station lists are in the Android app only.

| Mode or tab | For | SDR |
|---|---|---|
| AM, NFM, WFM, LSB, USB, CW | Listening, with squelch, recording and playback | any |
| [WFM with stereo and RDS](#fm-stereo-rds-and-station-scan) | FM stations: names, radio text, station scan | any |
| [DAB+](#dab) | Digital radio with text, pictures and technical details | any |
| [WIFI](#wifi-mode-hackrf) | Wi-Fi networks, devices and channel use, 2.4 and 5 GHz | HackRF |
| [BT](#bt-mode-hackrf) | Bluetooth devices and connections, Logitech mice and keyboards | HackRF |
| [CATV](#catv-mode-hackrf-cable-tv) | Cable TV: channels, signal quality, station lists, radio | HackRF |
| [ADS-B](#ads-b-mode-aircraft) | Aircraft: position, height, speed and call sign, on a map | RTL-SDR, HackRF, file |
| [AIS](#ais-mode-ships) | Ships: position, speed, name and destination, on a map | RTL-SDR, HackRF, file |
| [BALLOON](#balloon-mode-weather-balloons) | Weather balloons: position, height, temperature, humidity and wind, on a map | RTL-SDR, HackRF, file |
| [Airband list](#airband-list-air-stations-around-you) | Air stations around you by name, marked when heard | RTL-SDR, HackRF |
| [PAGER](#pager-mode-flex-and-pocsag) | Pager messages: FLEX (Dutch P2000) and POCSAG | any |
| [ISM](#ism-mode-remotes-sensors-and-smart-home) | Remote controls, weather and tyre sensors, and smart home (Tado, Z-Wave), at 433, 868, 315 and 390 MHz, in one table with filters; a lamp remote at 2.4 GHz | any |
| [ISM, Zigbee band](#zigbee-and-philips-hue-hackrf) | Philips Hue and other Zigbee smart homes, and Thread, at 2.4 GHz: who talks to whom | HackRF |
| [SLOW](#slow-mode-very-slow-signals) | Signals with symbols of a second to minutes: very fine waterfall, phase and frequency over time, [eye patterns](../docs/advanced.md#eye-patterns) | any |
| [SA](#sa-mode-spectrum-analyser) | Spectrum analyser with sweeps, markers and limit lines | any |
| [LAB](#lab-mode-test-signals) | Decoding test signals, also from the [ADF Lab](https://github.com/richtoy/esp32-adf4351-lab) transmitter | any |
| [Microscope](#microscope-inside-a-signal) | Any signal taken apart, step by step, from a built-in example or what you are receiving | none needed |
| [Measure tab](#measure-tab) | Frequency, noise, bandwidth and hopping of a signal | any |

"Any" means an RTL-SDR, a HackRF, an rtl_tcp server or a recorded file; SA needs an SDR that can
be tuned. A public [web receiver](#web-receivers-web-888-and-kiwisdr) works for AM, NFM, LSB, USB, CW and SLOW.

**First steps:** install the [driver](#sdr-drivers), choose the SDR on the **Source** tab, press
**Start** (F5) and choose a mode on the **Demodulation** tab. The manual pages for
[FM](../docs/fm-stations.md), [DAB+](../docs/dab.md), [Wi-Fi](../docs/wifi.md) and
[Bluetooth and Logitech](../docs/bluetooth.md) explain what the values mean. They describe the phone
app, but the values are the same. [Typical antennas](../docs/antennas.md) shows what fits each kind of
signal. **User guide** in the app's ⚙ menu opens this page.

## Running

[Download the latest version](https://github.com/richtoy/Etherlark/releases/latest), unpack the zip
and run `etherlark.exe`. The program isn't signed, so Windows may show a warning.

This guide describes the newest source code. Not in version 1.0.1 yet: AIS mode, BALLOON mode, ISM mode (with Zigbee), SLOW mode, web receivers, the airband list,
Freeze, live view and recordings in the Microscope and its modes other than WIFI, enlarging panels, and **User guide** in the ⚙ menu. To use those now,
[build the app](#building).

`etherlark.exe` is self-contained (no extra DLLs). Settings live in `%APPDATA%\Etherlark`,
recordings go to `%USERPROFILE%\Etherlark recordings` by default. Settings and recordings from before
the app was called Etherlark are taken over at the first start; the old settings folder,
`%APPDATA%\RFAnalyzer`, stays as a backup.

The window is drawn with DirectX 12, or with Vulkan on a PC without it. If it doesn't open, set the
environment variable `WGPU_BACKEND` to `gl` (OpenGL) or `vulkan` before starting the program.

### SDR drivers
- **RTL-SDR (incl. Blog V4)**: install the WinUSB driver once with [Zadig](https://zadig.akeo.ie/)
  (Options > List all devices, pick "Bulk-In, Interface (Interface 0)", WinUSB, Replace driver).
- **HackRF**: works with the standard WinUSB driver the HackRF installer / Zadig provides.
- **rtl_tcp**: any rtl_tcp server, host:port in the Source tab.
- **Web receiver**: no driver, see [below](#web-receivers-web-888-and-kiwisdr).
- **File**: cu8 / cs8 / cs16 / cf32 IQ files; frequency and rate are read from names like
  `..._97000000Hz_2304000sps.cu8`.
  While a file plays, the bar at the bottom pauses it and jumps to where you click. Drag with the
  right mouse button to loop a piece.

### Window and panels

Everything fits in windows from a quarter of a full HD screen to a full 4K one:

- In a small window the text and buttons become smaller by themselves, down to a scale of 0.8. Turn
  off **Smaller in a small window** (⚙ menu or Display tab) to always keep the **UI scale** you
  chose. Ctrl + and Ctrl - change that scale, Ctrl 0 restores the usual one.
- The panels beside the spectrum give way before the spectrum does. Drag a panel's edge to change its
  width; double-click the edge for the usual width. If there is no room for both panels, the settings
  fold away to a strip with ▶ on the left.
- **🗖** in the corner of the info panel, the spectrum and most separate windows enlarges that part for a
  while. **Esc** or the same button puts it back, and so does choosing another mode. The pictures in
  a panel grow with it.

## Modes

How most modes get their message out of the received signal is shown in pictures in
[How the Demodulators Work](../docs/how-demodulators-work.md).

### FM stereo, RDS and station scan

1. Choose **WFM** and tune to a station. Stereo and RDS can be switched on and off on the
   Demodulation tab.
2. Good gains: HackRF amp on, LNA 24, VGA 30; RTL-SDR 20-28 dB. More can overload the receiver.
3. **Stations…** opens the station list. **Scan FM band** measures the band, then checks each
   signal for stereo and RDS. This takes a few minutes.
4. **▶** in a row tunes to that station; **◀** and **▶** next to the presets step through them. You
   can give each station a name of your own.

The panel shows the station name, the radio text, and how well RDS is received. **RDS details…**
opens everything the station sends. The values are explained in the
[FM manual page](../docs/fm-stations.md#rds-details).

### DAB+

1. Choose **DAB+**.
2. Set the gain: RTL-SDR AGC off, 30-40 dB; HackRF amp on, LNA 24, VGA 40.
3. **Scan** searches all channels. The number next to it is the time spent on each one: longer
   finds weak ensembles more reliably, and a full scan takes about 38 times as long.
4. Pick an ensemble from the channel list, then a station.

**Details…** opens the technical pages: Services, Ensemble (how the capacity is divided), Signal
(error rates, constellation, transmitters) and Now playing. An SNR of about 10 dB or more gives
sound without gaps. More help: [DAB+ manual page](../docs/dab.md).

Steady carriers inside the block and signals beside it are filtered out before decoding
(`dab/condition.rs`), so a clock spur in a channel doesn't stop it from locking.

### LAB mode (test signals)
[![LAB mode decoding 4-FSK from ADF Lab](../docs/assets/windows/rfa-lab-4fsk.jpg)](../docs/assets/windows/rfa-lab-4fsk.jpg)

Reads test signals, for example from the [ADF Lab](https://github.com/richtoy/esp32-adf4351-lab), a small transmitter
you can build yourself.

192 kS/s channel, 1–90 kHz wide. Decodes 2-FSK, 4-FSK, OOK, 4-ASK and Morse:
- frequency-vs-time and amplitude-vs-time traces (optionally frozen at each burst), [eye diagram](../docs/advanced.md#eye-patterns)
  and symbol-level histogram;
- carrier offset, tone spacing, measured symbol rate, SNR;
- frames `AA AA AA AA | 2D D4 | len | payload | CRC-16/CCITT-FALSE` (MSB first; 4-level schemes
  Gray-coded 00, 01, 11, 10) shown as text with the CRC result, frames OK/bad and error rate.

**Link to ADF Lab** reads `http://adflab.local/api/rf` once a second. With **follow** ticked, LAB
copies the transmitter's modulation, rate and frequency, and counts the frames that match what was
sent. It also shows the PLL settings and the frequency error between receiver and transmitter.

[![LAB mode decoding Morse, following ADF Lab](docs/rfa-lab-morse.jpg)](docs/rfa-lab-morse.jpg)

### Measure tab
[![Measure tab: ADF Lab hopping over 12 channels, all of them found](../docs/assets/windows/rfa-measure-hop.jpg)](../docs/assets/windows/rfa-measure-hop.jpg)

Strongest signal (interpolated frequency and level), other peaks in dBc, noise floor, SNR, 99 %
occupied bandwidth, phase noise at 1 k/10 k/100 k/1 MHz offsets, optional 1 s max hold, and a
peak-frequency history that finds hop channels, spacing, dwell and hop rate. Its time resolution is
one spectrum frame; the frame rate is set on the Display tab. "Ignore the DC spike" (on by default)
leaves out the receiver's own spike in the middle. With the ADF Lab link on, the tab also tells how
many of the transmitter's channels were seen. A step-by-step guide with the transmitter is in the
[ADF Lab user manual](https://github.com/richtoy/esp32-adf4351-lab/blob/main/docs/USER_MANUAL.md).

### SA mode (spectrum analyser)
[![SA mode: ADF Lab carrier in a 20 kHz span with three traces, markers, channel power and a limit line](../docs/assets/windows/rfa-sa.jpg)](../docs/assets/windows/rfa-sa.jpg)

The other modes always show the whole band the SDR receives (the sample rate); zooming only
magnifies it. SA mode works like a bench spectrum analyser: you set what to look at, and the
analyser picks how to measure it.

| Span | How it is measured |
|---|---|
| ≤ 75 % of the sample rate | One tuning. Narrow spans are shifted to 0 Hz and decimated first (**zoom FFT**), so the resolution follows the span: a 10 kHz span gets about 6 Hz RBW instead of 500 Hz. When there is room, the radio is tuned beside the span so the DC spike is outside it (LO offset). |
| wider | **Swept**: the span is cut into segments; for each one the radio retunes, discards the first two blocks (PLL settling), averages and copies its bins into the sweep. With *Hide the DC spike* on (the default) each segment is tuned so the DC spike falls just beside it (segments of about 36 % of the sample rate); off, segments are 75 % wide with DC in the middle. The trace updates as the sweep goes; the waterfall gets one row per sweep. In SA mode the RTL-SDR uses short USB transfers (~8 ms) so each retune shows up quickly. |
| 0 (zero span) | Power against time at the centre frequency through an RBW-wide filter: trace time 0.1 ms – 10 s, optional video trigger (rising through a level). The trace shows the highest power of each moment; **mean** is the mean power of everything received. |

Controls (right panel):
- **Frequency**: centre, span, start, stop (type `433.92M`, `100k`, `2.4G` or plain MHz and press
  Enter); span buttons (one tuning, 100 MHz … 1 kHz, zero span, the SDR's full range, ×2, ÷2).
  On the spectrum: Ctrl+wheel changes the span around the pointer, drag moves the centre, the
  wheel steps the centre by a tenth of the span.
- **Auto sample rate** (on by default): the lowest rate whose usable band holds the span, the
  fastest for sweeps (RTL-SDR at most 2.4 Msps). Narrow spans then cost little CPU: a 20 kHz span
  on the HackRF runs at 2 Msps instead of 20.
- **Bandwidth**: RBW automatic (about span/600) or chosen; the real RBW, bin width, FFT size and
  sweep time are shown at the top. VBW as RBW/1…/300 = averaging that many spectra (in power).
  Detector (peak, sample, average, negative peak) decides how the points under one pixel column
  become one plotted point. *Hide the DC spike* interpolates across the receiver's DC spike.
- **Amplitude**: reference level and dB/div (10 divisions), Auto, and **dBm calibration**: put
  marker 1 on a signal of known level (e.g. ADF Lab at −4 dBm through a 20 dB attenuator = −24 dBm),
  enter the generator level and attenuation, press *Calibrate on marker 1*. The offset is only valid
  at the gain it was measured at; the panel warns when the gain has changed.
- **Traces**: three traces, each clear/write, max hold, min hold, average (power) or view (frozen).
  Trace 3 can also show **T1 − T2** around the middle graticule line (= 0 dB): freeze a reference
  in trace 2 and watch what changes in trace 1 (a filter's response, a tuning adjustment).
- **Markers**: four markers, normal, delta (to marker 1) or noise (dB/Hz, corrected for the window's
  noise bandwidth). Peak, next peak, next peak left/right, marker → centre, marker → reference
  level, track peak, and **Count**: a frequency counter that interpolates the signal's peak between
  bins (to a few % of a bin, e.g. ±5 Hz in a 100 kHz span). A click on the spectrum places the
  active marker; markers can be dragged.
- **Measurements**: channel power in a set bandwidth around the centre, with ACPR (adjacent
  channels at a set spacing, in dBc); a limit line or a **limit mask** with PASS/FAIL and the worst
  margin. A mask is a list of points `offset kHz : dB` relative to the centre (the same offset
  twice makes a step), in absolute units or in dBc relative to the highest peak, e.g.
  `-50:-60, -12.5:-60, -12.5:-25, -6.25:-25, -6.25:0, 6.25:0, 6.25:-25, 12.5:-25, 12.5:-60, 50:-60`.

Measured with an RTL-SDR (R828D, gain 15.7 dB) and ADF Lab at 350 MHz through 20 dB: the noise
floor drops from −80 dBFS (full band) to −100 dBFS in a 10 kHz span (5.8 Hz RBW); a 100 MHz sweep
takes 3.1 s (56 segments); after calibration the carrier reads −24.2 dBm on a marker and −24.3 dBm
as channel power in 25 kHz. With the HackRF (amp off, LNA 32, VGA 30; offset +17.8 dB) a 100 MHz
sweep takes 0.32 s (14 segments at 20 Msps) and zero span reads −24 dBm. The HackRF shows its own
clock spurs, strongest at 20 Msps (e.g. 320 MHz = 16 × 20 MHz at −17 dBm); the automatic rate keeps
narrow spans at lower rates where they are weaker.

What an SDR can't do like a real analyser: there is no input attenuator (only the SDR's gains),
and the RTL-SDR's 8-bit converter limits how far below a strong signal a weak one can be seen. At
low gain the floor is set by the converter, not the antenna: raise the gain for weak signals and
recalibrate.

### WIFI mode (HackRF)
[![WIFI mode scanning 2.4 GHz channels 1-13](docs/rfa-wifi-scan.jpg)](docs/rfa-wifi-scan.jpg)

1. Choose the HackRF, press **Start** and choose **WIFI**.
2. Choose 2.4 or 5 GHz. Good gains: amp on, LNA 32, VGA 20. 5 GHz needs an antenna made for it.
3. Tick **Scan 1–13** (at 5 GHz **Scan all**) to see the whole band, or pick one channel.
   **Reset** empties the tables.

It listens to one Wi-Fi channel at 20 Msps (set automatically) in the **2.4 GHz** band (channels 1–13)
or the **5 GHz** band (36–64, 100–140, 149–165), or scans the whole band.
- **Networks** from beacons and probe responses, both the old 802.11b kind (1/2 Mbit/s) and OFDM
  (6 Mbit/s and up, the only kind on 5 GHz): name, BSSID, channel, security (Open / WEP / WPA /
  WPA2 / WPA3), signal, beacon interval announced and measured, beacon rate.
- **Devices sending data** (addresses from data frames to an access point, their network and
  highest rate) and **devices looking for networks** (probe requests, with the names they ask for).
- **OFDM packets by generation**: 802.11a/g, 802.11n, 802.11ac, 802.11ax.
- **Channel occupancy**: share of time each channel carries energy, Wi-Fi or not, of at least 8 dB
  above the noise (whatever the detection threshold).
- **Packet timing**: every burst over the last 20 ms, 100 ms or 1 s, and the latest packets with
  type, rate, addresses, length, duration and the gap before each one.

<details>
<summary><b>How the decoding works</b></summary>

Decoding, 802.11b: power-detected bursts → Barker despreading (resampled to 22 Msps) →
DBPSK/DQPSK → descrambler → PLCP header (CRC-16) → PSDU → FCS (CRC-32). 5.5/11 Mbit/s CCK frames
are recognised from their header only.

Decoding, OFDM: frequency offset from the short and long training fields → LTF timing → channel
estimate → per symbol: 64-point FFT, equaliser, pilot phase tracking, soft demapping (BPSK to
64-QAM) → de-interleaver → de-puncturing → Viterbi (K = 7) → descrambler → FCS. Legacy (802.11a/g)
packets are decoded in full up to 800 bytes, longer ones as far as their MAC header; 802.11n/ac/ax
packets give their length from the L-SIG and their generation from the next symbols.

Where the power detector leads to nothing, a second search looks for the preambles themselves (the
Barker code's 1 µs comb, the short training field's 0.8 µs period). It finds 802.11b beacons near
the noise level and packets that run together; only frames with a good FCS are kept. On six 2.4 GHz
recordings this raised the number of good frames by two thirds, for about a quarter to a third of one
CPU core.

</details>

[![WIFI mode on 5 GHz channel 36](docs/rfa-wifi-5ghz.jpg)](docs/rfa-wifi-5ghz.jpg)

Tested live (network names and addresses covered above):
- 2.4 GHz, original antenna, LNA 16 dB, VGA 30 dB: the home router's 802.11b beacons with WPA2 and a
  measured 100 ms interval (80–85 % pass the FCS on a busy channel); OFDM decoding added a
  neighbour's network that beacons only at 6 Mbit/s, about 190 OFDM frames a second, and the
  devices sending data at up to 54 Mbit/s.
- 5 GHz, channel 100, RF amplifier on, LNA 32 dB, VGA 30 dB, threshold 5 dB: two access points of
  the home network, about 8 of every 10 beacons decoded with a 5 GHz antenna; RTS, CTS and Block
  Acks decode with good FCS, and 802.11ac data is recognised.

Tips: good gains with the amplifier on are LNA 32 dB and VGA 20 dB in both bands. On 5 GHz use an
antenna made for 5 GHz: a 2.4 GHz antenna was about 13 dB weaker there, and the 5 GHz antenna about
14 dB weaker at 2.4 GHz. The threshold starts at 6 dB and is the same for both bands. Lower it to
5 dB for weak networks at 5 GHz, and raise it to 8 dB at 2.4 GHz to save computing: weak beacons are
found there anyway.

<details>
<summary><b>Survey from the command line</b></summary>

`etherlark.exe --wifi-survey --band 5 --amp --lna 32 --vga 20
--threshold 5 > survey.txt` visits every channel of a band (or `--channels 1,6,11`) for
`--dwell-ms` (default 2000) with the same decoder and prints, per channel, the noise floor, clipping,
occupancy, packets by generation and FCS results, then a table of the access points with the share of
their beacons that was decoded. `--amp-compare` listens with the RF amplifier off and on in turn and
gives its gain from the beacons of the same access points. Receive only. The output holds other
people's network names: keep it private. `--record file.cs8 --channels 11` saves one channel's IQ
instead, to test the decoder with.

</details>

### Microscope (inside a signal)
[![Microscope, step 7 of 8: the dots of one symbol and the bits they stand for](../docs/assets/windows/rfa-microscope.jpg)](../docs/assets/windows/rfa-microscope.jpg)

Takes a signal apart, step by step, from the radio wave to what it says. Every mode has something to
show, and it works without a radio too: for each kind of signal there is a computed example with
made-up contents, read by the app's own decoders.

1. Open it from the ⚙ menu, and choose an example in the list at the top left.
2. **Back** and **Next**, or the left and right arrow keys, go through the steps. A click on a part
   of the signal at the top jumps to it.
3. **For the curious** opens the numbers behind a step. At the end
   it has a link to the source file on GitHub that does this step in the decoder, and the name of
   the function to look for.

**What you are receiving.** Press **❄** in the toolbar, or **Freeze** in the window. That opens
the last moments of the signal (up to 12 seconds, less at a high sample rate) while reception goes on.
If there are several messages in it, a list shows them all: click one.
When you change the mode, the frozen signal goes. In a mode with a sound (AM, FM and so on) you then
see the running signal at once (**Live**), in the others press **Freeze** again.

[![DAB+ in the Microscope: every carrier turns by one of four angles](docs/rfa-microscope-dab.jpg)](docs/rfa-microscope-dab.jpg)

| Mode | What you see |
|---|---|
| AM, NFM, LSB, USB, CW, LAB | The radio wave as a turning arrow, slowed down, beside the sound it makes. **Live** shows it while you listen |
| WFM | The same, and what is hidden beside the music: the stereo sound and RDS, down to its bits |
| DAB+ | 1536 carriers, echoes and how late they are, the repair of the bits, and the table of contents. The sound itself isn't taken apart |
| WIFI | 802.11a/g in eight steps, and old 802.11b. Newer packets (802.11n, ac, ax) stop after their first header |
| BT | Bluetooth LE and classic packets, from the frequency jumps to the fields of a message |
| CATV | 256 points that carry 8 bits each, the repair, and the packets with the station list |
| ADS-B, AIS, PAGER | Pulses or tones, bits, checksums, and the message |
| BALLOON | Two tones, the mask or double bits, the repair, and the message with its sensors and position |
| ISM | Pulses and their lengths, or two tones, then what the remote, sensor or smart home device says |
| ISM, Zigbee band | The arrow that turns by quarters, the 16 patterns of 32 chips and which one fits, and who talks to whom |
| SLOW | A line in 300 Hz, its arrow in real time, and what a narrow filter is good for |

**Moving arrows.** The drop-down list below the picture sets how much slower than in reality it
moves. Pause it, step through it, or drag the slider to a moment.

**Wi-Fi recordings.** **Open a Wi-Fi recording…** lists every packet of a recording, made in the
WIFI mode with one channel chosen (HackRF, 20 million samples a second).

[![Microscope with a recording: the bar with all packets, and what is in one of them](docs/rfa-microscope-recording.jpg)](docs/rfa-microscope-recording.jpg)

- Click a packet, in the list or on the bar, to take it apart. The mouse wheel zooms the bar in, down
  to single packets.
- **Save this packet…** makes a small recording of one packet.
- Recordings can be large (40 MB a second). The app reads only the piece it needs, so that is no
  problem.

Recordings of other modes: play the file as the source, and press **❄** when something interesting comes.

**Privacy.** Contents show only where the mode shows them too. Of Wi-Fi data, Bluetooth connections,
Logitech devices and smart home messages you see the outside, and "not shown" for the rest. Pager
messages and codes of remotes are gone when you leave the mode. **Hide names and addresses** is for
screenshots.

### BT mode (HackRF)
[![BT mode on advertising channel 37](docs/rfa-ble.jpg)](docs/rfa-ble.jpg)

1. Choose the HackRF with a 2.4 GHz antenna, press **Start** and choose **BT**.
2. Good gains: amp on, LNA 32, VGA 20.
3. Choose what to look for:

| View | Shows |
|---|---|
| **Low Energy** | Devices that announce themselves: phones, watches, trackers, sensors |
| **Connections** | Low Energy devices in use, also Logitech mice and keyboards with the **green Logi Bolt** logo |
| **Classic** | Connections of headphones, speakers and car kits |
| **Logitech** | Logitech mice and keyboards with the **orange Unifying** star |

4. Pick a channel or a range, or let it **Cycle** through all of them.

To find your own mouse or keyboard, use it while you look: at rest a Logitech device sends nothing,
and a connection carries hardly any data. The [Bluetooth manual page](../docs/bluetooth.md) explains
every view and value.

**Low Energy.** Devices advertise on channels 37, 38 and 39. The table shows each device's address
and its kind (public, static, private), its name or maker (the Bluetooth SIG's full list), what it is
where its data tells (Windows laptop, iPhone, Find My tag, SmartTag, Fast Pair accessory...), signal
over noise, packets, advertising interval and when it was last heard. Point at a cell for more: at
the address for the services and the frequency error, at the packets for the count per channel. Below
are a 10-second timeline and the latest packets.

**Connections.** The two sides of a connection meet every 7.5 ms to 4 s, each time on another of 37
channels. Ten are received at once, so about a quarter of the packets. The table shows the address
(random, new with every connection), packets with contents per second, signal, the interval between
meetings and the rate. A mouse or keyboard sends contents only while it is used, which tells which
connection is its. What it could be is a guess from interval and packet length.

[![Active Low Energy connections: a mouse and a keyboard with a Logi Bolt receiver](docs/rfa-bt-connections.jpg)](docs/rfa-bt-connections.jpg)

**Classic.** These connections hop over 79 channels 1600 times a second; 19 are watched at once.
The app counts them as "piconets": a piconet is one device in charge and the devices linked to it.
The table lists part of the address and the packet types, which hint at music, calls or an idle link.
"Idle connection" means linked, but hardly any packet carries data. "Calling this device" means that
some device is trying to reach the one with this address. Question marks in an address stand for the
bytes that are not known: names and the rest of the address are never
sent in the clear.

[![Classic view: music from a phone to headphones, and two idle connections](docs/rfa-bt-classic.jpg)](docs/rfa-bt-classic.jpg)

**Logitech.** Unifying devices are not Bluetooth: they use one of 24 channels between 2405 and
2474 MHz. The table shows the address, whether it is a mouse or a keyboard, the channel in MHz,
the signal of the device and of its receiver, and the packet rate. Point at the packet count for the
repeated packets. "Reconnecting" can show for a while when a device wakes up. Cycling stays on a range while a device
is in use there ("cycle on hold") and goes on 30 s after the last key or movement.

[![Logitech view: a Unifying keyboard with touchpad in use](docs/rfa-bt-logitech.jpg)](docs/rfa-bt-logitech.jpg)

Names and addresses are covered in these pictures.

"Hide keep-alive" (in Logitech "Hide keep-alive and ACK") leaves the packets that only keep a
connection up out of the packet list; the table still counts them. The contents of packets, such as
keys, movements and sound, are not shown or kept.

<details>
<summary><b>How the decoding works</b></summary>

**Low Energy** (`ble.rs`): the HackRF is tuned 5 MHz below the channel to keep its DC spike off the
signal. fs/4 mix → ±650 kHz low-pass and decimate to 4 Msps → correlation with the
preamble + access address 0x8E89BED6 → frequency error from those 40 known bits → each bit decided by
comparing five bits of signal with all 32 ideal GFSK waveforms → dewhitening → PDU → CRC-24. If the
CRC fails, the six least certain bits are tried flipped, one or two at a time. Half the packets are
decoded at 6.5 dB signal to noise in 1 MHz; the first version (a frequency discriminator) needed 12.
ADV_EXT_IND packets show on which channel their data follows; that data itself is not received.

**Connections** (`bleconn.rs`): the connection's address and the start value of its checksum are only
told when it starts; here they are read off the packets, and a connection counts when two packets on
different channels agree in both. Simulated, nearly all packets are read at 10 dB signal to noise in
2 MHz.

**Classic** (`btclassic.rs`): every packet starts with an access code made from the lower 24 address
bits of the device in charge. A filter bank watches 19 of the channels at once (one of four ranges, or
cycling). 8 more address bits come from the header checksum. The packet types of an idle connection
can stay unknown.

**Logitech** (`logitech.rs`): Nordic nRF24 radios ("Enhanced ShockBurst", 2 Mbit/s). Six channels are
received at once (one of four ranges, or cycling). Packets have no fixed sync word, so they are found
by their power and confirmed by their CRC-16 and Logitech's own checksum. Half of them are read at
10.5 dB signal to noise in 2 MHz (simulated). The devices send a bare carrier for about 48 µs before
each packet.

</details>

<details>
<summary><b>Survey from the command line</b></summary>

`etherlark.exe --bt-survey --amp --lna 32 --vga 20 > survey.txt`
listens 10 s (`--dwell-ms`) on each advertising channel and prints packets, CRC errors, clipping and
the devices; `--classic` does the four classic ranges instead, `--logitech` those of Logitech's devices, `--connections` those of active Low Energy connections. `--record file.cs8 --channels 38` or
`--record file.cs8 --mhz 2471` saves the IQ. The output holds other people's device names and
addresses: keep it private.

</details>

Both modes play IQ recordings too: record at 20 Msps in WIFI or BT mode, then open the file.
The decoders of both modes are in [`nativewireless/rust`](../nativewireless/rust/src/lib.rs), shared with
the Android app. In that folder, `RFA_WIFI=file.cs8 cargo test --release wifi_recording -- --ignored --nocapture`
(or `RFA_BLE=` / `ble_recording`, `classic_recording`) prints what the decoders find in a recording.

### CATV mode (HackRF, cable TV)
Explores a cable TV feed (tested on Ziggo, the Netherlands). The HackRF is connected to the
cable outlet; check the levels first (a cable carries strong signals) and start with the amp off.

1. Choose the HackRF, press **Start** and choose **CATV**.
2. **Sweep** finds the carriers, **Probe** checks what they are.
3. Click a carrier and **Lock** it to see its quality and the stations in it.
4. **▶ Listen** plays a radio station, about 6 s after the click. Free radio stations on other
   channels have the button too, in the list **Other multiplexes' services**. Their frequencies can take a minute to
   arrive; regional stations are listed without one.

[![CATV mode after a sweep and a probe: the whole cable at the top right, the carriers below](../docs/assets/windows/rfa-catv-sweep.jpg)](../docs/assets/windows/rfa-catv-sweep.jpg)

[![CATV mode locked on a 256-QAM channel: constellation, signal quality and the services in it (names covered)](docs/rfa-catv-lock.jpg)](docs/rfa-catv-lock.jpg)

In more detail:

- **Sweep** 100–1000 MHz (20 Msps, 10 MHz per tuning, 100 kHz bins, about 1 s per sweep, can
  repeat and average). Carriers are classified by shape: 8 MHz single-carrier QAM (DVB-C or
  EuroDOCSIS 3.0), wide flat blocks (DOCSIS 3.1 OFDM), narrow carriers. Click the overview or a
  table row to select one. The main spectrum shows the whole sweep and keeps it afterwards (the
  HackRF itself hears only 20 MHz at a time); the waterfall gets one line per sweep. **Lock** and
  **Listen** switch the display to the live 20 MHz around the channel, **Stop** goes back to the
  sweep, **Clear** forgets it.
- **Probe N QAM**: a quick blind demodulation of every QAM channel: symbol rate (6.900 MS/s =
  DVB-C, 6.952 MS/s = EuroDOCSIS downstream), QAM order, MER, and whether an MPEG-TS comes out.
- **Lock**: decodes one channel continuously and shows the constellation, MER, QAM order, symbol
  clock offset, Reed-Solomon counters, and what the transport stream carries: services from the
  SDT (this multiplex and, via SDT-other, the rest of the network), the operator's channel list
  from the NIT (with a Lock button per multiplex), the network time (TDT) and the PIDs. A stream
  dominated by PID 0x1FFE is reported as DOCSIS.

<details>
<summary><b>How the receiver works, and what was measured</b></summary>

The receiver is blind (no knowledge of the channel needed): DC and I/Q imbalance correction,
symbol rate from the cyclic line of |x|², carrier offset from the x⁴ line, Gardner timing with
the RRC filter (α = 0.15) as its interpolator, a 64-tap fractionally spaced widely-linear equalizer (CMA, then decision-directed
with a PLL), the best of 16/64/256-QAM by MER. Then J.83 Annex A: differential quadrant decoding,
byte packing, sync search (0x47 / inverted 0xB8), Forney deinterleaver (I = 12), RS(204,188) and
energy-dispersal descrambling. The bit mapping that worked last (at first the one of the Ziggo network) is tried first
on every channel.

After Reed-Solomon the decoder makes up to eight more passes: the packets it could correct
say which symbols were sent, and with those as known symbols the phase is tracked again and the
other packets are decoded again. What breaks most of them is that the received phase jumps by 6
to 20 degrees for some 20 to 150 symbols and back, many times a second (probably in the HackRF).
From the second pass on a path search (`phase.rs`) finds those jumps: 24 possible phases per
symbol, where staying is free, a small step is cheap and a jump is expensive. The repair costs
computing time: on an i9-12900T the live radio player takes 35 to 45 % of real time.

Measured on the Ziggo feed (256-QAM): the HackRF's MER tops out at about 29 dB (phase noise and
the 8-bit ADC); 256-QAM wants about 30 dB for error-free reception. At 28.5 dB about half of the
packets fail without the extra passes, and about 1 in 10 with four passes that don't follow the
phase jumps. With the path search it is 1 to 2 in 100 (live, on 322, 330 and 434 MHz). Best gains depend on what is in front of the HackRF. Cable straight into the HackRF
(at most about -28 dBm in total here): amp on, LNA 32, VGA 10; LNA 40 overloads it. Behind an
attenuator of about 10 dB: amp on, LNA 40, VGA 6 to 8; with ~+18 dB of external gain LNA 32, VGA 4. Too much gain anywhere in front (a single broadband amplifier straight on
the cable) overloads it with the whole cable spectrum, and the MER drops to ~21 dB whatever the
HackRF's own gains. `--catv-amp-test MHz` checks the HackRF's own amplifier with a CW carrier.

</details>

**Radio.** Once a channel is locked and its PMTs have arrived, each free service with MPEG
Layer II (MP2) or AAC-LATM sound gets a **▶ Listen** button. The player records 3.6 s at a
time and decodes it on several cores (9 pieces of 0.5 s in parallel) while the next 3.6 s
records, then plays it through the normal audio output: the sound starts ~6 s after the click
and stays that far behind. MP2 goes through symphonia, AAC-LATM through the faad2 that DAB+
uses. On Ziggo the Dutch stations are MP2 (434 and 322 MHz), the German public ones AAC-LATM
(434 MHz).

Damaged sound is never played, because wrong bits in MP2 come out as loud chirps. The bytes of
packets that Reed-Solomon couldn't repair stay marked down to the audio decoder. An MP2 frame
(24 ms) then loses only the damaged pieces of 2 ms, unless its beginning is hit; an AAC frame is
lost as a whole. The hole is filled with the sound on both sides of it, repeated at its own pitch
and blended; longer holes fade to silence. The time stamps (PTS) keep everything in its place.
Live, 86 to 97 % of the frames arrived intact and the rest was filled in, most of the MP2 ones
only in part. When the PC can't keep up, the player makes fewer passes.

If a station stays silent after you start it, press **Stop** and **Start**: now and then the
HackRF starts with poor reception.

Headless (prints to the console): `--catv-sweep [startMHz stopMHz] [--probe]`,
`--catv-lock MHz [rounds]`, `--catv-capture MHz file.cs8`, `--catv-file file.cs8`, `--catv-amp-test MHz`,
`--catv-radio MHz service_id [seconds] [out.wav]` (record, decode, write the sound to a WAV),
`--catv-listen MHz service_id [seconds]` (the live player without sound output), each with
`--amp --lna N --vga N` (default amp off, LNA 8, VGA 12). Example:
`etherlark.exe --catv-lock 458 12 --amp --lna 32 --vga 10`.

### ADS-B mode (aircraft)

Aircraft send their position, height, speed and call sign on 1090 MHz, once or twice a second and
unencrypted, so that air traffic control and other aircraft can see them.

1. Choose **ADS-B**. The app tunes to 1090 MHz and sets the sample rate (RTL-SDR 2.4 Msps, HackRF
   4 Msps) and gains. When you leave the mode, your earlier settings come back.
2. Aircraft appear on the map and in the table after their second message. Click one for everything
   it sends.
3. Optional: enter your own position for the distances and range rings. It stays in the settings
   file on your PC.

[![ADS-B mode with made-up aircraft: the map with range rings, and the table](../docs/assets/windows/rfa-adsb.jpg)](../docs/assets/windows/rfa-adsb.jpg)

*(The aircraft in this picture are made up.)*

Reception is by line of sight, so an [antenna for 1090 MHz](../docs/antennas.md#aircraft-positions) near a window or outside helps most. In one
on-air test with a HackRF, amp on, LNA 40 and VGA 40 (the starting values) were best: 14 aircraft in a
minute, against 4 with the amp off and VGA 30.

<details>
<summary><b>How the receiver works, and what was measured</b></summary>

A message is 56 or 112 bits of 1 µs each, sent as pulses in the first or second half of the bit
(PPM). The receiver looks for the four pulses of the preamble, also between two samples, and then
finds the most likely row of bits with a path search that takes into account that a sample can hold
parts of two half bits. The checksum (CRC-24) decides whether the message counts. One wrong bit is
repaired, but only for an aircraft that was heard before. Aircraft send their position in two halves
(CPR); it is known when both have arrived.

Decoded, of 100 simulated messages at 2.4 Msps:

| Signal over the noise | Etherlark | dump1090-mutability 1.15 `--fix --phase-enhance` |
|---|---|---|
| 10 dB | 24 | 22 |
| 12 dB | 76 | 79 |
| 14 dB | 95 | 93 |
| 16 dB | 100 | 100 |

The country in the table follows from the aircraft's address. That list comes from
dump1090-mutability (see the [licences](THIRD-PARTY-LICENSES.txt)); the rest is our own code.

</details>

### AIS mode (ships)

Ships send who they are, where they are and where they are going, so that they don't run into each
other. Big ships have to, many yachts do. They use two channels, 161.975 and 162.025 MHz, and nothing
is encrypted. The app receives both at the same time.

1. Choose **AIS**. The app tunes to 162 MHz and sets the sample rate (RTL-SDR 1.024 Msps, HackRF
   2 Msps) and gains. When you leave the mode, your earlier settings come back.
2. Ships appear on the map and in the table. A ship under way sends its position every few seconds,
   one at anchor only every three minutes, and its name and destination every six: give it some time.
   Click a ship for everything it said.
3. Optional: enter your own position for the distances. It is the same one as in ADS-B mode, and
   stays in the settings file on your PC. Change it when you take the receiver somewhere else.

[![AIS mode with made-up ships: the map, one ship's details, and the table](../docs/assets/windows/rfa-ais.jpg)](../docs/assets/windows/rfa-ais.jpg)

*(The ships in this picture are made up.)*

- **Map:** the mouse wheel enlarges it, a double-click shows everything again. The colour tells the kind of
  ship. Squares are stations on the coast and diamonds are buoys and lights; a ring is a buoy that
  exists only on the map. **Coast stations and buoys** hides them all.
- **Red, and on top of the table:** an active emergency beacon, such as from a life raft.
- **Texts for everybody** are warnings that coast stations send.
- Ships heard nothing of for 20 minutes disappear. Nothing is saved.

The signal travels about as far as you can see, and a bit beyond: usually 20 to 50 km over water. A view of the
water matters most, such as from a balcony, then an [upright antenna](../docs/antennas.md#ships): a wire of 46 cm is right for 162 MHz. If
ships are missing while the spectrum shows short bursts on both channels, the receiver may be off
frequency; from three ships on, the app tells you when it is.

<details>
<summary><b>How the receiver works, and what was measured</b></summary>

A message takes one or more slots of 27 ms. The frequency jumps 2400 Hz to either side, 9600 times a
second (GMSK). The app looks for the known bits at the start, which also tell the exact time, frequency and
phase. Then it follows the signal's phase with 16 candidates for the row of bits at a time, and keeps the
one that fits best (Viterbi). A checksum (CRC-16) and a length that fits the type of message decide
whether it counts.

Decoded, of 500 simulated messages of one slot, by signal over noise in 9.6 kHz:

| 6 dB | 7 dB | 8 dB | 9 dB | 10 dB | 11 dB |
|---|---|---|---|---|---|
| 30 % | 60 % | 83 % | 96 % | 99 % | 100 % |

**Not tested yet on real ships.** So far all signals were computed, because the sea is far away from
where the app is made. The decoder gnuais 0.3.3 can read the computed signals, and the library pyais
finds the same contents in the messages.

The country follows from three digits of the ship's number. That list comes from pyais (see the
[licences](THIRD-PARTY-LICENSES.txt)); the rest is our own code.

</details>

### Airband list (air stations around you)

Shows which towers, approach units, military bases and area control sectors you may be able to hear
from where you are, by name, and marks the ones on which there was a signal.

1. Open **⚙ > Airband** and enter your position: the code of an airfield nearby (such as EHAM) or
   coordinates. It is the same position as in ADS-B and AIS mode, and stays on your PC.
2. The table lists the stations within the distance you choose. The ones you can expect to hear
   themselves come first, then those of which you can only hear the aircraft; nearest first in both.
3. Click **▶** at a station to listen: the app tunes to it in AM. The names also stand in the
   spectrum, green when heard.
4. **▶ Watch the band** steps through all the listed channels and notes when it heard each one, and
   how strong. It needs the radio for itself, so you hear nothing meanwhile. While you listen
   yourself, the channels in view are marked too.

[![The airband list around Schiphol, with test signals](../docs/assets/windows/rfa-airband.jpg)](../docs/assets/windows/rfa-airband.jpg)

*(The list in this picture is real, the signals are test signals.)*

**What "heard" means.** There was a signal on that frequency, for at least a quarter of a second and
at least 10 dB (adjustable) above the noise around it. Another station on the same frequency gives
the same mark. A signal that is there nearly every time the app listens is probably interference: after
ten passes of the watch (three to six minutes) it is marked *constant* and no longer counts as heard. Stations speak only now and then, so one that isn't marked may
simply have been silent.

**What you can expect.** These frequencies travel by line of sight. A tower 30 km away is often out
of reach from indoors, while an aircraft at 10 km height can be heard from over 300 km. That is why
area control such as Maastricht Radar is listed as *Aircraft only*.

**Where the list comes from.** Airfields worldwide come from [OurAirports](https://ourairports.com/data/)
(public domain; volunteers keep it up, so there are gaps and old entries). Dutch airfields and area
control sectors come from the official guide of [LVNL](https://eaip.lvnl.nl), and Dutch air bases,
with their UHF channels, from the
[MilAIP](https://www.ministryofdefence.nl/topics/m/milaip-military-aeronautical-information-publication)
of the Netherlands Ministry of Defence (CC BY-SA 4.0). The names and frequencies of four sectors over
Belgium and Luxembourg (Olno, Nicky, Koksy, Lux) are from the guide of [skeyes](https://ops.skeyes.be). None of them
endorses this app. Belgian and German military UHF is missing, because those guides may not be copied
freely; add the stations you know under **Add or restore stations**. The list is part of the app, and is refreshed
with a new version.

**Not for navigation.** Frequencies change every few weeks. In some countries listening to air traffic
is not allowed; check the rules where you are.

<details>
<summary><b>Channel names and frequencies</b></summary>

Voice channels in Europe are 8.33 kHz apart, and their names are not exactly their frequencies:
channel 119.480 is transmitted on 119.475 MHz, and channel 119.485 on 119.4833 MHz. The table shows the
name, as pilots and charts do, and the app tunes to the real frequency.

`tools/airband/build.py` makes the worldwide list from the OurAirports files. The Dutch lists are
text files in `windows/assets/airband`.

</details>

### PAGER mode (FLEX and POCSAG)

Shows the messages of pager networks: FLEX at all speeds (1600, 3200 and 6400 bit/s) and POCSAG at
512, 1200 and 2400 bit/s. The protocol and speed are recognised automatically.

1. Choose **PAGER** and pick a network: **P2000** (169.650 MHz, the Dutch emergency services, FLEX)
   or **DAPNET** (439.9875 MHz, radio amateurs, POCSAG). For another one, tune to its frequency.
2. The panel shows whether the network is received, how many errors were repaired, and the messages
   with time, address and text. **Search** filters them.
3. **Cover texts** hides what the messages say, for example when others can see the screen.

[![PAGER mode with made-up messages, texts covered](../docs/assets/windows/rfa-pager.jpg)](../docs/assets/windows/rfa-pager.jpg)

*(The messages in this picture are made up.)*

**Other people's messages.** Pager messages are not encrypted, and they can be about people in
trouble. The app keeps the last 500 in memory only: it writes them to no file, and they are gone
when you leave the mode. An IQ recording does contain them. In the Netherlands, receiving is
generally allowed with an ordinary receiver
([article 139c](https://maxius.nl/wetboek-van-strafrecht/artikel139c/lid2) of the criminal code),
but passing on or publishing what the messages say can be an offence
([article 441](https://maxius.nl/wetboek-van-strafrecht/artikel441)). Other countries have other
rules. This is not legal advice.

<details>
<summary><b>How the receiver was checked</b></summary>

The decoder is our own code. Test signals made by its tests (four FLEX modes, three POCSAG speeds;
texts, numbers and group calls) were also decoded with
[multimon-ng](https://github.com/EliasOenal/multimon-ng) 1.3.0, with the same result.

</details>

### ISM mode (remotes, sensors and smart home)

Remote controls, wireless sensors and smart home devices share a few bands, called ISM bands. This mode shows
everything it knows there in one table. It only receives. What you don't want to see, you hide. An RTL-SDR is enough.

1. Choose **ISM** and a band: **433** (most of it in Europe), **868** (Tado, Z-Wave, newer weather stations and gates),
   **315** (remotes and tyre sensors in America and Japan), **390** (garage doors in America) or **2450** MHz (a lamp
   remote; needs a HackRF). **Zigbee**, beside them, is for [Philips Hue and the like](#zigbee-and-philips-hue-hackrf)
   and has a screen of its own. You can also type another frequency. The app watches 1 MHz to either
   side. It sets the sample rate, and the mode has gains of its own; your earlier settings come back when you
   leave it. The table starts again when you change the band.
2. **Devices** shows one row per device, with the latest it sent. **Messages** shows every transmission,
   newest first. **Smart home**, in the 868 band, shows [Tado and Z-Wave](#smart-home-radio-at-868-mhz) in detail.
3. Click the type in a row to see the details, and to hide it: **Hide this device** for a single one,
   such as the neighbour's weather station, or **Hide all** of that type.
4. The switches after **Show** hide whole groups: smart home, weather, tyres, remotes and unknown signals. For
   the messages, the confirmations and wake-up calls of smart home devices can be left out as well.
5. **Cover numbers** hides codes, numbers and addresses, for example in a screenshot. The search box finds a type,
   number or name.

[![ISM mode with made-up devices: the filters, the details of a tyre sensor and the table](../docs/assets/windows/rfa-ism.jpg)](../docs/assets/windows/rfa-ism.jpg)

*(The devices in this picture are made up.)*

**Hidden devices** stay hidden after a restart. The list **Hidden types and devices** shows them again. Hiding only
changes the table: the app goes on receiving. Messages *to* a hidden smart home device are hidden too. A
weather sensor chooses a new number with new batteries, and then appears again. A remote with
rolling codes and no readable number can only be hidden by type.

**What is saved.** The filters are saved, but not the code, number or address of a hidden device: only its type and a
short check value that thousands of numbers share. In rare cases, another device of the same type has the same
value and is hidden too.

**One signal, one row.** The pulses of a weather sensor often look like an unknown remote as well. When a
sensor is recognised at the same moment and frequency, the table shows only the sensor.

Earlier builds had four separate modes for this: REMOTE, SENSOR, HOME and ZIGBEE. Their settings and bookmarks open in
ISM, and the names you gave to smart home devices are kept.

#### Remote controls

Shows what remote controls send when a button is pressed: which type it is, the button, the serial
number and the code. It only receives; it can't send or copy a remote.

Press a button on a remote, and click its row to see everything about it. If nothing appears, look at the
spectrum: a remote close by can overload the receiver. Turn the gain down, or go a few metres away. Repeats of
one press count as one message.

**Lamps at 2.4 GHz.** The choice **2450** is for the remote of Lalumi lamps (Brilliant LD201594), and
needs a HackRF. It shows the button, the group, the brightness level and the counter. Its signal was
measured from one such remote. Other 2.4 GHz lamp remotes use other signals and are not recognised.

**One signal, several names.** Many remotes use nearly the same pulses and have no checksum. The app
shows the type that fits best, and the others behind *Could also be*. Signals that it does not
know are listed as *Unknown* with their pulse lengths.

**Fixed and rolling codes.** With a fixed code, every press is the same. With a **rolling code**, each
press is different, and part of it is encrypted. The app shows the readable part and leaves the
encrypted part as it is: it contains no manufacturer keys.

**Treat codes like keys.** They can be your neighbour's too. The app keeps the last 300 presses in
memory only: it writes them to no file, and they are gone when you leave the mode. An IQ recording
does contain them.

<details>
<summary><b>All types</b></summary>

- **Gates and garage doors:** Alutech AT-4N, Allstar Firefly, Ansonic, Beninca ARC, BETT, CAME, CAME Atomo,
  CAME TWEE, Chamberlain Code, Clemsa, Ditec GOL4, Doitrand, FAAC SLH, FAAC TM, Gate TX, HCS362,
  Hörmann HSM, KeeLoq, KingGates Stylo 4k, Linear, Linear Delta 3, Marantec, Marantec 24,
  Mastercode, MegaCode, Nice Flo, Nice Flor-S, V2 Phoenix, PPA, Prastel, Proteco, Revers RB2, Roger,
  Security+ 1.0 and 2.0, SMC5326, Telcoma Edge
- **Blinds:** AOK, BelKorn, Dooya, Jarolift, Nero Radio, Nero Sketch, Power Smart, Somfy Telis and
  Keytis
- **Sockets, lamps and switches:** Elplast, Feron, Intertechno V3, Legrand, Princeton (PT2262,
  EV1527), Philips fan, Holtek, Holtek HT12X, Holtek HT6P20B, Dickert MAHS
- **Alarms, sensors and other:** Doorbell, Freezer, Gangqi, Hay21, Hollarm, Honeywell 5800, Honeywell
  doorbell, iDo 117/111, Keyfinder 1 and 2, Magellan, Nord Ice, Treadmill 37

</details>

<details>
<summary><b>Where this comes from and how it was checked</b></summary>

The choice of types, and what is known about their signals, come from the Sub-GHz part of the
[Flipper Zero Unleashed firmware](https://github.com/DarkFlippers/unleashed-firmware) (GPL-3.0),
with thanks to its authors. The decoder itself was written for this app.

Its tests make a signal for each type, with uneven pulses and noise, and with invented codes. For
about 50 types, real recordings from that project were decoded with the same result. The other types
have only been tested with our own signals: Allstar, BelKorn, Beninca, Chamberlain, Ditec, Doorbell,
FAAC TM, HCS362, Honeywell 5800, HT6P20B, Jarolift, Keyfinder 1 and 2, the rolling Nero Radio,
Nord Ice, PPA, Prastel and Treadmill. *Philips fan* (a ceiling fan with light, not Hue) isn't in that
project: it was measured from one remote.

</details>

#### Weather stations and tyre sensors

Shows what wireless weather sensors and the pressure sensors in car tyres send. It only receives.

A weather sensor sends every 15 to 90 seconds. Most tyre sensors send about once a minute while the car drives,
and hardly ever when it stands still. Click a row, and hold the mouse pointer over a value to see it in
other units, such as psi or km/h.

**Which one is mine?** Compare the values with your own display. Weather sensors choose a new number when
the battery is changed. The *channel* is the position of the switch in the battery compartment.
**Rain** is a counter that only goes up: today's rain is the difference with this morning.

**One signal, several names.** Many shops sell the same sensor under different names. Some types have a
short checksum, or none. Those are shown only after they are heard twice, with the others that fit
behind *Could also be*. Pressures are above the air around, as on a pump. For some car makes, the scale
is only known roughly.

**Tyre sensors and privacy.** The number of a tyre sensor never changes, so it can tell that a certain
car passed by. The app keeps numbers in memory only, forgets a tyre sensor after ten minutes, and
writes nothing to a file. **Cover numbers** hides them, for example in a screenshot. An IQ
recording does contain them.

<details>
<summary><b>All types</b></summary>

Types with a \* were tested with signals made by our own tests only, not with a real recording.

- **Weather, 433 MHz:** Alecto V1 (thermometer, rain, wind), Alecto WS-1200, Ambient F007TH, Ambient TX-8300,
  Auriol AFT 77 B2, AFW2A1, AHFL and HG02832, Baldr rain gauge\*, Bresser 3CH (old and new), Cotech 36-7959,
  Digitech XC-0324, Ecowitt WH53, EMOS E6016\*, its rain gauge, E6018\* and TTX201, Eurochron, Eurochron EFTH-800, Fine Offset
  WH2, WH2A, WH5, WH0530, WH1050, WH1080 and WH3080, Geevon TX16-3 and TX19-1\*, GT-WT-02, GT-WT-03, Hideki,
  Hyundai WS Senzor, inFactory, Kedsum, LaCrosse TX3/TX4/TX7\*, TX22U, TX141, WS-2310\*, WS-3600 and WS7000,
  Nexus, Opus XT300 (soil), Oregon Scientific (22 types; the THGR810, PCR800, UV800 and some others\*),
  Philips AJ3650, Prologue, Rubicson, Rubicson 48942, Sainlogic SA8\*, Springfield (soil), TFA Drop, TFA Pool,
  TFA Twin Plus, TFA 30.3225\*, Telldus, ThermoPro TP11, TP12 and TX2C, Vauno EN8822C, WT450.
- **Weather, 868 MHz (some also at 433):** Bresser 5-in-1, 6-in-1, 7-in-1\* and lightning\*, Davis Vantage,
  Ecowitt WH25, WH31, WH32, WH40, WH41, WH51, WH65, WN20, WN34, WN38, WS68\*, WS69, WS80\*, WS85\* and WS90,
  Emax and Vevor\*, LaCrosse TX22U, TX29 and TX35, TFA 30.3151, TFA 30.3196, TFA Marbella, ThermoPro TX7B.
  The old Fine Offset WH24 looks the same as the WH65, but its wind and rain values come out too low.
- **Tyres:** Abarth (VDO TG1C), Airpuxem\*, AVE\*, BMW Gen 2/3\*, BMW and Audi Gen 4/5, Careud, Citroën (VDO), EezTire,
  EGQ Q85, Ford (VDO), Gear Hive, Honda (TRW), Hyundai (VDO)\*, Hyundai Elantra (TRW), Jansite TY02S, Solar\* and TY588,
  Jeep (Continental), Kia (TRW)\*, Mercedes Sprinter, Nissan, Porsche\*, Renault, Renault 0435R\*, Schrader (GG4,
  GM, SMD3MA4, BMW, motorcycles, FSK), Sefis M3, SmarTire, SP372, Steelmate, Toyota (Pacific PMV-107J and
  PMV-C210), truck sensors, TRW GQ4-70T\*, TyreGuard 400, valve caps with a solar display, Zeepin.

</details>

The formats were learnt from [rtl_433](https://github.com/merbanan/rtl_433) (GPL-2.0-or-later) and its many
contributors. The code is our own, written in Rust, and so are its tests. The recordings of that project
were used for a private check only.

#### Smart home radio at 868 MHz

Many European smart home devices don't use Wi-Fi but a radio of their own at 868 MHz. In the **868** band,
**Smart home** shows which of them talk, when, to whom and how strong they are. An RTL-SDR is enough.

| Channel | Used by |
|---|---|
| 868.33 MHz | Tado heating, the classic range (not Tado X, which uses Thread at 2.4 GHz) |
| 868.40 MHz | Z-Wave at 9.6 and 40 kbit/s |
| 869.85 MHz | Z-Wave at 100 kbit/s |

The app receives all three channels at once. Wait, or use a device: switch a Z-Wave lamp, or change the
temperature in the Tado app. Most of these devices are silent for minutes at a time. Click a device to give it
a name and to see only its packets. The name also appears in the table.

[![The smart home view with made-up devices: channels, time line, device table and packets](../docs/assets/windows/rfa-ism-smart-home.jpg)](../docs/assets/windows/rfa-ism-smart-home.jpg)

*(The devices in this picture are made up.)*

- **Time line**: the last 30 seconds, a line per device. Blue is a message, green its confirmation,
  orange a wake-up call.
- **Wake-up call**: a radiator valve sleeps to save its battery and listens for a moment, once a second
  for Tado. To reach it, the bridge sends a row of short calls that count down to the message.
- **Repeated** and **Confirmed**: a sender that hears no confirmation sends again. Many repeats point to
  a device with poor reception. A weak confirmation may also be missed here, by your antenna.
- **Transmitting**: the share of the time a device is on the air. In most of this band the European
  rules allow 1 % or less.

**What it doesn't show.** The contents of messages. Tado and newer Z-Wave devices encrypt them; older
Z-Wave devices don't, and then the app names the kind of command (switch, meter, battery) but not
what it says, because the neighbours' homes are on these channels too. Nothing is saved except the
names you give. **Cover numbers** replaces the addresses for a screenshot.

<details>
<summary><b>How the receiver works, and what was measured</b></summary>

All of these signals are 2-FSK: the carrier jumps between two frequencies, 20 to 29 kHz to either side.
Every frame starts with an alternating pattern and a fixed mark. The receiver looks for that mark
wherever a signal rises above the noise, reads the bytes behind it, and accepts the frame if
its checksum is right. The slow Z-Wave speeds have a checksum of only one byte, so a network is shown
from its second frame on.

Decoded, of simulated frames at 2.4 Msps (signal over the noise in 100 kHz):

| | 8 dB | 10 dB | 12 dB | 14 dB |
|---|---|---|---|---|
| Tado | 8 of 10 | 10 | 10 | 10 |
| Z-Wave 9.6 and 40 kbit/s | 18 of 20 | 19 | 20 | 20 |
| Z-Wave 100 kbit/s | 1 of 10 | 7 | 10 | 10 |

The Tado format was measured from the author's own devices. Z-Wave follows the public standard
ITU-T G.9959. Not included: Z-Wave Long Range and the wake-up beams of Z-Wave.

</details>

#### Zigbee and Philips Hue (HackRF)

Philips Hue lamps, switches and sensors talk **Zigbee**, a radio of their own at 2.4 GHz, in between the
Wi-Fi channels. So do IKEA, Osram, Aqara and many others. The **Zigbee** band of ISM shows their networks: who talks to whom, when,
and how strong each device is. **Thread**, which many Matter devices use, sends in the same way and appears too.

It needs the HackRF and an antenna for 2.4 GHz, such as one from a Wi-Fi router.

[![The Zigbee band with a made-up Hue network: channel use, networks, time line, devices and packets](../docs/assets/windows/rfa-zigbee.jpg)](../docs/assets/windows/rfa-zigbee.jpg)

*(The devices in this picture are made up.)*

1. Choose **ISM**, then **Zigbee** in the row of bands, and press **Start**. The HackRF takes in 20 MHz for this, so
   it can't receive the other bands at the same time. The receiver hears four of the 16 channels at a time and visits
   them all in turn.
2. Switch a lamp. When your network appears, press **Stay here**: then nothing on its channel is missed.
   Hue uses channel 11, 15, 20 or 25. The Hue app shows and changes it in the settings of the bridge.
3. Click a device to give it a name and to see only its packets. To find out which one is which, switch off its
   power, or press its button.

- **Channel use**: blue is Zigbee and Thread, grey is anything that is on the air, mostly Wi-Fi. A channel with little
  grey is a good one for your lamps.
- **On the air**: the last 20 seconds, a line per device. Blue is a message, green its confirmation, orange is
  upkeep: lamps greet their neighbours every 15 seconds or so, and sleeping devices ask whether there is something for them.
- **Passed on**: lamps pass messages on to others, so that they get further than one radio reaches. The app
  recognises a message that is passed on, and counts it once.
- **Repeated** and **Confirmed**: a sender that hears no confirmation sends again. Many repeats point to poor
  reception or a busy channel. A weak confirmation may also be missed here, by your antenna.
- **Seems to be**: a guess from how a device behaves. Something that passes messages on has mains power, something
  that asks for its messages sleeps and has a battery. The app can't tell a lamp from a socket.
- **Maker**: from the first digits of the long address. Some lamps of other brands use a radio module of, for example,
  Silicon Labs, and then show that name.

**What it doesn't show.** The contents. Zigbee and Thread encrypt them with a key that only your network knows, so
the app can't see whether a lamp goes on or off, or its colour. It can't send anything either. Nothing is saved except the names you
give. **Cover numbers** replaces the addresses for a screenshot. Hue lamps can also be used by Bluetooth without a
bridge; those are in the BT mode.

<details>
<summary><b>How the receiver works</b></summary>

Zigbee and Thread share the radio standard IEEE 802.15.4. Every 4 bits are sent as one of 16 patterns of 32
chips, 2 million chips a second. The sender swings its carrier left and right for the even chips, and up
and down for the odd ones (O-QPSK with half-sine pulses). Each packet begins with the same pattern eight times.
The receiver looks for that repetition, measures the frequency error from it, compares each following piece
with all 16 patterns, and accepts the packet if its 16-bit checksum is right.

In simulation, with senders up to 140 kHz off, it reads 9 of 10 packets whose signal is 3 dB above the noise in the
channel, and all at 12 dB. Each channel has its own thread, so a computer with four cores or more is best.

The network numbers and short addresses come from the open part of each message. Maker names come from the public
register of the IEEE.

</details>

### BALLOON mode (weather balloons)

Weather services all over the world let balloons go up twice a day, so that they are high at 0 and 12 o'clock UTC. Below
each hangs a radiosonde: a small box that measures temperature and humidity, finds its place by GPS, and
sends it all unencrypted, about once a second, at 400 to 406 MHz. The wind follows from how the balloon drifts. At 25 to 35 km
the balloon bursts, and the box falls down on a small parachute while it goes on sending.

1. Choose **BALLOON** and press **Start**. A HackRF takes in the whole band (8 Msps). An RTL-SDR takes in a third of it: the
   app goes through the three parts, 7 seconds each, and stays where it hears a balloon. Or choose a part yourself.
   The mode has its own gains, and your earlier settings come back when you leave it.
2. Each balloon appears in the table and on the map, with a line behind it in the colour of its height. A white cross
   marks where it burst.
3. Click one, in the table, on the map or in the spectrum, for everything that it says. The picture below shows
   temperature and humidity against height, as meteorologists look at the air.
4. Optional: tick **Antenna position** for the distance, and the direction and angle to look for it. It is
   the same position as in ADS-B mode, and stays on your PC.

[![BALLOON mode with a real balloon: the map, the table, and what it measured](../docs/assets/windows/rfa-balloon.jpg)](../docs/assets/windows/rfa-balloon.jpg)

*(An iMet-4 from Beauvechain in Belgium, received in the night of 2 January 2027 and played from the recordings.)*

**When?** Most go up 45 to 75 minutes before 0 and 12 UTC and are in the air for two to three hours. Some stations do so
only once a day, or a few times a week. A balloon sends with 0.1 W or less, but nothing stands in the way once it is high: at 10 km it can be heard over
about 350 km, at 30 km over 600 km. That needs an antenna with a clear view of the sky, best outdoors: one for the 70 cm band,
or a wire of 18 cm. A balloon 200 km away is only a few degrees above the horizon, and indoors it can vanish altogether. So look at
[SondeHub](https://sondehub.org), a map of what others receive, for one that is close.

**Many signals, side by side, between 403 and 405 MHz?** That may be your own screen: a 4K screen on a fast DisplayPort link (8.1 Gbit/s)
radiates just there, in lines 33 kHz apart. Keep the antenna away from the screen and its cable, or let the screen sleep while you listen
with `--decode balloon`.

| Maker and type | What the app reads |
|---|---|
| Vaisala RS41 | Everything, and which other instrument it carries (such as an ozone sensor). Temperature and humidity appear when its calibration data have arrived: it sends them in 51 portions, one a second. The military RS41-SGM encrypts its position and measurements |
| Graw DFM-06, DFM-09, DFM-17 | Position, height, wind and temperature; no humidity |
| Meteomodem M10, M20 | Position, height, wind, temperature and humidity |
| InterMet iMet-1, iMet-4 | Position, height, temperature, humidity and air pressure; the app works out the wind. They send no serial number and no date. The Belgian and Dutch air bases use them |

Other types, such as LMS6, MRZ or the older RS92, are not read. Heights are above the ellipsoid that GPS uses: in the Benelux
about 45 m more than above the sea. Only the iMet gives its height above the sea.

<details>
<summary><b>How the receiver works, and what was measured</b></summary>

A filter bank cuts the band into channels. Several times a second the app looks where something between 2 and 20 kHz wide is sent, and
opens a channel there. In it, three receivers look for the start pattern of each maker, at any moment and up to some kHz beside the
frequency. Errors are repaired as far as each type allows: Reed-Solomon in the RS41, where the bytes that
were hardest to read are marked as doubtful; Hamming codes in the DFM; and for the Meteomodem and InterMet types, which have only a checksum, by
trying the least sure bits. The iMet sends a whistle on ordinary FM, like the first telephone modems (Bell 202). For it the app also takes a
steady line of interference out of the channel, which would otherwise cover the balloon. Positions that don't fit the one before are left out,
and an iMet appears only after a second message that agrees with the first, since its short checksum can be right by chance.

Received, of 20 simulated messages (for the DFM: of 17 positions) at each signal-to-noise ratio in 10 kHz:

| | 4 dB | 6 dB | 8 dB | 10 dB | 11 dB | 12 dB |
|---|---|---|---|---|---|---|
| RS41 | 0 | 15 | 20 | 20 | 20 | 20 |
| DFM | 16 | 17 | 17 | 17 | 17 | 17 |
| M10 | 0 | 0 | 0 | 4 | 18 | 20 |
| M20 | 0 | 0 | 0 | 14 | 19 | 20 |
| iMet (of 42, its position and weather are separate messages) | 0 | 34 | 41 | 41 | 41 | 41 |

It was also tried on recordings of real balloons: two RS41 (177 messages in 179 seconds, each with a correct checksum) and two DFM-06 that send at the
same time. On 2 January 2027 the app received its first balloons live: an iMet-4 from Beauvechain and an RS41 from Essen, with an RTL-SDR and a 14 cm antenna indoors,
up to 108 messages a minute. The M10 and M20 were only tried with simulated signals so far.

The formats were worked out by radio amateurs. They were learnt from [rs1729's RS](https://github.com/rs1729/RS) (GPL-3.0), whose formulas for the
sensors are partly by DF9DQ and stsst, and from [radiosonde_auto_rx](https://github.com/projecthorus/radiosonde_auto_rx) (GPL-3.0). The code here is our own.

</details>

### SLOW mode (very slow signals)

For signals that take a second or minutes for one symbol: time signals, slow Morse (QRSS), WSPR, or your
own phase and frequency modulation. It shows them, down to the eye pattern of their symbols; it doesn't decode them. Such signals are only a
few hertz wide or less, so even very weak ones stand out once the picture is fine enough.

[![SLOW mode with a made-up signal](../docs/assets/windows/rfa-slow.jpg)](../docs/assets/windows/rfa-slow.jpg)

*(A simulated signal: phase symbols of 4 s on a drifting carrier in the middle, four tones to its right.)*

1. Choose **SLOW**, type a frequency or press one of the presets, and press **Start**. DCF77 on
   77.5 kHz is a good first try, but too low for an RTL-SDR or HackRF: use a
   [web receiver](#web-receivers-web-888-and-kiwisdr) for it, and for shortwave without a good antenna.
2. The waterfall shows up to 300 Hz around that frequency. **Width** and **Resolution** make it finer. A
   resolution of 0.1 Hz needs 15 s of signal for one row, 0.01 Hz needs 2.5 minutes.
3. Click a line in the waterfall: the filter goes there, and the plots below show phase,
   frequency and level of what passes. Phase symbols are steps in the first plot, frequency
   symbols steps in the second.
4. If the phase bends away slowly, tick **Follow drift**. It measures the strongest line and takes its wandering
   out. That needs a line that is always there: leave it off for signals that hop between tones.

The app keeps the last two hours of these 300 Hz. A change of width, resolution or filter also applies
to what was received before, so there is no need to wait for the signal to come again.

**Eye pattern.** Tick **Eye pattern** to lay the newest symbols over one another. An open middle means that
they can be told apart: [how to read an eye pattern](../docs/advanced.md#eye-patterns).

[![Eye patterns of a QPSK and a 4-FSK signal](../docs/assets/windows/rfa-slow-eye.jpg)](../docs/assets/windows/rfa-slow-eye.jpg)

*(Two simulated signals of 2 symbols per second: QPSK with root raised cosine shaping, and 4-FSK with Gaussian shaping.)*

- Choose the kind of signal: 2-FSK, 4-FSK, 2-ASK (also on/off keying), 4-ASK, 2-PM and 4-PM (small phase steps
  that leave a carrier), BPSK, QPSK, 8-PSK, or a differential PSK.
- Give the symbols per second, from 0.01 to 10. The app looks for the exact rate up to 2 % either side.
- Choose the shaping: none, Gaussian (BT), root raised cosine or raised cosine (roll-off). The wrong one closes
  the eye. **Receive filter** off shows the signal as it comes, which suits time signals: try DCF77 as 2-ASK
  with 1 symbol per second and a filter of 20 Hz.
- Put the filter on the middle of the signal, and make it wide enough. If it is too narrow, the app says so.
- Drift and fading are taken out by themselves. **Follow drift** has no influence here.

The pictures share the height of the window. When it gets tight beside an eye pattern, only the plot that suits
the signal stays; click **Phase**, **Frequency** or **Level** to choose another. Drag the panel wide to see
waterfall and eye side by side.

It needs at least 22 symbols, and about 100 for a good picture: 100 s at 1 symbol per second, 17 minutes at 0.1.
**No clear symbols** means that noise would look the same. A PSK doesn't tell which of its phases is 0°, so the
circle may be turned.

**What to expect.** On long wave the phase stays usable for minutes. On shortwave the ionosphere
moves: tests on 5 MHz with four web receivers kept the phase over 1 to 2 s well, over 5 s only
partly. There, use tones at least 0.5 Hz apart for symbols that take longer.

**Exact frequencies.** Every receiver is a little off. Tune to a carrier whose frequency is known, open
**Receiver's own frequency error** and press **Correct**. An RTL-SDR also drifts while it warms up.

### Web receivers (Web-888 and KiwiSDR)

Hundreds of people share their shortwave receivers on the internet. Choose **Web receiver** on the
**Source** tab, then **Choose receiver…** for the public list of
[Web-888](https://www.rx-888.com/web/rx.html) receivers. With your position set in the ADS-B mode, the
nearest come first; the position isn't sent. For a [KiwiSDR](http://kiwisdr.com/public/), open their list in
the browser, copy the link of a receiver and paste it as **Address**.

They send 12 to 36 kHz at a time, between 0 and 30 or 60 MHz: enough for AM, NFM, LSB, USB, CW and SLOW.
The other modes need a receiver of your own.

These receivers have places for a few listeners only. Stop when you are done, and choose one with free
places. The owner sees your internet address and that Etherlark connects, and can limit the time or
allow only their own web page. The app then says so and doesn't insist. When a connection breaks, it
tries again three times.

### Command line
`etherlark.exe [file] [--file F] [--mode am|nfm|wfm|lsb|usb|cw|dab|lab|wifi|bt|catv|adsb|ais|pager|ism|zigbee|balloon|slow] [--freq 97.3M] [--dab-channel 12C] [--start] [--microscope | --microscope-file F]`

Testing helpers: `--fm-scan` (scan the FM band into the presets, log in `%APPDATA%\Etherlark\fm_scan_log.txt`), `--scan N [--scan-lna-step D]` (DAB scans, log in `dab_scan_log.txt`), `--quit-after-scan`, `--airband` (open the airband list), `--airband-watch` (also start watching; add `--start`).

`--decode adsb|ais|pager|home|remote|sensor|ism|zigbee|balloon|slow` decodes without a window and prints what it hears, from a radio (`--rtl` or
`--hackrf`; `--web host:port` for slow signals; with `--seconds N`, `--gain`, `--amp`, `--lna`, `--vga`) or a recording (`--file F`).
The exe is a window program, so redirect its output to a file to see it. Pager
texts and the codes of remotes are only counted, and the numbers of tyre sensors left out, unless you add `--show-text`, and the addresses of
smart home and Zigbee devices are replaced unless you add `--show-addresses`. `--list` prints every packet (ships: as `!AIVDM` sentences, which other ship programs can read), or for
sensors every transmission and the signals that no decoder knows. `ism` prints a line per device, or with
`--list` per message, always without numbers. `balloon` prints what each balloon said last, and with `--list` every position.
`--mode zigbee` opens the Zigbee band of ISM. For `--decode zigbee`, `--channel 11` to `26` stays on one channel; without it the receiver visits them all.
For `slow`, add `--freq`, and `--offset`, `--width`, `--track`, `--time` or `--capture` as on the screen.
`--eye 4fsk --baud 1.4648 --shape gauss:0.5` adds the figures of an eye pattern (shapes `none`, `gauss:BT`, `rrc:ROLLOFF`,
`rc:ROLLOFF`; with `--symbols N` and `--no-filter`).

Shortcuts: F5/Space start/stop, arrows step, PgUp/PgDn big steps, M mute.

## Building

Cross-compiled from Linux (mingw-w64, posix threads):

    rustup target add x86_64-pc-windows-gnu
    apt install mingw-w64
    cargo build --release --target x86_64-pc-windows-gnu

build.rs compiles the DAB decoder (`../nativedab`), librtlsdr and libhackrf (from this repo) and
vendored libusb statically. Features: `dab`, `static-sdr` (both default).

Native build on Windows: MSVC does not work (libhackrf needs pthreads), use the GNU toolchain with
WinLibs MinGW-w64 (POSIX/UCRT): `rustup target add x86_64-pc-windows-gnu`, put WinLibs `bin` first
on PATH, set `CC_x86_64_pc_windows_gnu=gcc`, `CXX_x86_64_pc_windows_gnu=g++`,
`AR_x86_64_pc_windows_gnu=ar`, `CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER=gcc`, then
`cargo build --release --target x86_64-pc-windows-gnu`. `cargo test` runs the DSP/RDS/DAB-model unit tests.

## License

The Windows app as a whole is distributed under the GNU General Public License, version 3 or later
([full text](../LICENSES/GPL-3.0.txt)): its DAB+ decoder contains code from GNU Radio under GPL
version 3, and some of its Rust libraries are under the Apache License 2.0, which only goes together
with version 3. It is a modified version based on [RF Analyzer](https://github.com/demantz/RFAnalyzer),
copyright (C) Dennis Mantz.

[`THIRD-PARTY-LICENSES.txt`](THIRD-PARTY-LICENSES.txt) holds the notices of everything built into the
program, and is also in the app under **About**. After changing a dependency, run
`python3 tools/licenses/third_party.py` from the repository and commit the result.

When you pass on `etherlark.exe`, also offer the source code it was built from, for example by
publishing it as a GitHub release of the tagged version.
