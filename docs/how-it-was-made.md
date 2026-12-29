# How This Fork Was Made

[Manual contents](./index.md)

Everything that Etherlark adds to RF Analyzer was written with an AI assistant,
[Claude](https://claude.com/claude-code). Richard, who owns the fork, chose what
to build, connected radios and antennas, tested on the air and decided what went
in. Claude wrote the code and the documentation, and the
[scripts](https://github.com/richtoy/Etherlark/tree/master/tools/diagrams) that
draw its diagrams. The work started on 25 November
2026, from Dennis Mantz's finished open source app.

| Up to 27 December 2026 | Estimate | Likely range |
|---|---|---|
| Richard's own time | **about 6 man-days** | 4 to 8 |
| The same work by one experienced engineer without AI | **about 350 man-days** | 280 to 430 |

A man-day is 8 hours. Both figures are estimates, not records, and the rest of
this page shows where they come from.

---

## Richard's Time

Nobody kept a timesheet. The figure comes from the times of Richard's messages
to Claude and of the changes merged into the fork. Richard has confirmed that
it sounds right.

| Part of the work | How it was estimated | Hours |
|---|---|---|
| 25 to 29 November and 11 to 27 December | Times of about 300 messages | about 33 |
| 1 to 5 December | Times of code changes only, because no messages were available | about 13 |
| **Together** | | **about 46** |

- **Counting messages:** messages up to 30 minutes apart count as one stretch of
  work, and each stretch gets 10 minutes extra for reading and trying things.
- **Counting code changes:** the changes of 1 to 5 December span about 16
  hours. Four fifths of that is counted, roughly what the other days showed.
- **The range:** a 15 minute limit and half of the span give about 30 hours. A
  60 minute limit and the whole span with some preparation give about 62.
- **Spread:** work happened on 14 days within a period of 33 days. Some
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
| **Together** | **283-430** |

That is about one and a half years of work for one person.

**A cross-check:** the fork has about 47,000 lines of new code, with comments and
tests. At 90 to 130 finished lines a day, a common rule of thumb for work of
this kind, that gives 360 to 520 days. It is higher than the table, partly
because this code has unusually many comments.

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
