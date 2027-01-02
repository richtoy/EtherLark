# How This Fork Was Made

[Manual contents](./index.md)

Everything that Etherlark adds to RF Analyzer was written with an AI assistant,
[Claude](https://claude.com/claude-code). Richard, who owns the fork, chose what
to build, connected radios and antennas, tested on the air and decided what went
in. Claude wrote the code and the documentation, and the
[scripts](https://github.com/richtoy/Etherlark/tree/master/tools/diagrams) that
draw its diagrams. The work started on 25 November
2026, from Dennis Mantz's finished open source app.

| Up to 2 January 2027 | Estimate | Likely range |
|---|---|---|
| Richard's own time | **about 9 man-days** | 6 to 12 |
| The same work by one experienced engineer without AI | **about 650 man-days** | 510 to 780 |

A man-day is 8 hours. Both figures are estimates, not records, and the rest of
this page shows where they come from.

---

## Richard's Time

Nobody kept a timesheet. The figure comes from the times of Richard's messages
to Claude and of the changes merged into the fork. Richard has confirmed that
the figure up to the afternoon of 31 December, about 7½ man-days, sounds right.

| Part of the work | How it was estimated | Hours |
|---|---|---|
| 25 to 29 November and 11 to 27 December, 15:00 | Times of about 300 messages | about 33 |
| 1 to 5 December | Times of code changes only, because no messages were available | about 13 |
| 27 December, 15:00, to 2 January | Mostly times of code changes, and of the first message about each new subject | about 26 |
| **Together** | | **about 72** |

- **Counting messages:** messages up to 30 minutes apart count as one stretch of
  work, and each stretch gets 10 minutes extra for reading and trying things.
- **Counting code changes:** the changes of 1 to 5 December span about 16
  hours. Four fifths of that is counted, roughly what the other days showed.
  The days from 27 December were counted the same way: changes up to an hour
  apart count as one stretch, and together the stretches span about 32 hours.
- **The range:** a 15 minute limit and half of the spans give about 46 hours. A
  60 minute limit and the whole spans with some preparation give about 98.
- **Spread:** work happened on 20 days within a period of 39 days. Some
  were a few minutes long, others filled most of a day.

**Not counted:** hunting for radio interference, work on other lab instruments,
time spent thinking about the app away from the computer, and the hours in which
Claude worked alone. Time spent waiting for a build or a scan is counted if it
fell between two messages.

---

## The Work Without AI

This is what the result would take one senior engineer who already knows
Android, Rust, signal processing and the radio standards, and has the receivers
at hand. It includes design, code, tests, trying it on the air and finding
faults. Someone who had to learn those subjects first would need longer.

**Up to 27 December**

| Part | Man-days |
|---|---|
| **Android app, November:** FM stereo, RDS, DAB+, station scans and their screens | 58-89 |
| **Windows app, November:** the same functions as a new program in Rust | 64-96 |
| Test signals, measurements and the link to the ADF Lab transmitter | 15-22 |
| Spectrum analyser mode | 10-15 |
| Cable TV: sweep, 256-QAM receiver, error correction, station lists, radio, speed | 40-60 |
| Wi-Fi: 802.11b and OFDM receivers, 2.4 and 5 GHz, networks and channel load | 25-38 |
| Bluetooth: Low Energy and classic | 15-23 |
| Logitech Unifying and active Low Energy connections, incl. Logi Bolt | 14-22 |
| Wi-Fi and Bluetooth on the phone: shared decoder, screens, making it light enough | 16-24 |
| DAB+ reception: finding weak stations, echoes, interference, audio repair | 10-15 |
| Newer versions of the original app merged in, receiver and window fixes | 6-10 |
| Documentation: about 1,700 lines of guides, 15 pictures, 20 diagrams | 10-16 |
| **Subtotal** | **283-430** |

**27 December to the afternoon of 31 December**

| Part | Man-days |
|---|---|
| Aircraft (ADS-B): receiver, positions, list and screen | 10-15 |
| Pagers: FLEX and POCSAG | 10-15 |
| Smart home radio at 868 MHz: Z-Wave and Tado | 12-18 |
| Remote controls at 433 MHz, and a lamp remote at 2.4 GHz | 15-24 |
| Weather stations and tyre pressure sensors | 18-28 |
| Very slow signals, and receivers on the web | 10-15 |
| Airband list of the air stations around you | 7-11 |
| Microscope: a Wi-Fi packet decoded step by step, live or from a recording | 12-18 |
| Cable TV: phase jumps, damaged sound, radio on other channels | 8-12 |
| Fixes: RTL-SDR, DAB+ scan, AM volume, weak Wi-Fi, settings, Intel graphics | 8-12 |
| Etherlark's name and icon, licences, version number and two Windows releases | 4-6 |
| Documentation: about 1,000 more lines, 15 waterfall pictures, new screenshots | 6-9 |
| **Subtotal** | **120-183** |

**The night of 31 December to 1 January**

| Part | Man-days |
|---|---|
| Microscope for every mode, with Freeze: from a moving arrow for FM to a whole DAB or cable channel | 30-45 |
| Eye patterns for very slow signals | 8-12 |
| One ISM mode instead of separate remote, sensor and smart home modes | 5-8 |
| The Windows app scales the same way everywhere, and panels can be enlarged | 3-5 |
| One set of build scripts for both apps | 1-2 |
| **Subtotal** | **47-72** |

**1 and 2 January**

| Part | Man-days |
|---|---|
| Weather balloons: five kinds of radiosonde, map, sounding, tests on live balloons | 20-30 |
| Zigbee: Philips Hue, other networks and Thread | 15-23 |
| Ships (AIS) on a map, so far tried with computed signals only | 12-18 |
| Corrections after the reviews by other AI assistants, and a test with real receivers | 6-10 |
| Documentation: antenna guide with drawings, new screenshots, the introduction | 6-9 |
| Microscope: built-in examples of the new modes, and links to the source code | 2-3 |
| Version 1.1 for Windows and Android, and the script that makes its files | 2-3 |
| **Subtotal** | **63-96** |

**Together: 513 to 781 man-days**, about three years of work for one person.

**A cross-check:** the fork has about 94,000 lines of new code, with comments and
tests. At 90 to 130 finished lines a day, a common rule of thumb for work of
this kind, that gives 720 to 1,040 days. It is higher than the tables, partly
because this code has unusually many comments, and because the newer decoders
could build on the earlier ones.

**Not counted:** the original RF Analyzer, and the libraries that were reused.
DAB+ builds on [dab-cmdline](https://github.com/JvanKatwijk/dab-cmdline) and
[FAAD2](https://github.com/knik0/faad2), which are far larger than the code
written around them.

---

## Reading These Figures

- **They measure different things.** Dividing one by the other does not give the
  speed of an AI. Richard's days leave out Claude's own working time, and the
  second figure is a judgement about work that nobody did.
- **Estimates like the second one are often wrong**, and usually too low.
- **Finished is not the same as mature.** The new parts were tried with two
  receivers, mostly on one phone, and in one area. An app with years of users has
  met many more situations.
- **The start matters.** The Android features fit into an app that already had
  receivers, display and controls. Without Dennis Mantz's work, neither figure
  would be this small.
