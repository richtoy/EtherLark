# How the Demodulators Work

[Manual contents](./index.md)

The Windows app has a few more modes, described
[near the end](#aircraft-pagers-and-smart-home-radio) without diagrams. Each diagram shows, from top to bottom, how one mode gets its message out of the
[I/Q data](./how-it-works.md#the-output-of-the-sdr-iq-data). The plots come from
simulated signals; names and addresses in them are made up. Under **For the
curious** you find the numbers, and links to the source code.

**In the waterfall** shows how to recognise the mode on the screen. These
pictures are simulated, too, at the true width and speed of each signal and in
the app's own colours. The newest line is at the top. Real signals have
neighbours and more noise.

Found a mistake in a picture? The scripts that draw them all, and the pictures
as SVG files with searchable text, are in
[tools/diagrams](https://github.com/richtoy/Etherlark/tree/master/tools/diagrams).

If words like *arrow* or *filter* are new to you, read
[How It Works](./how-it-works.md) first.

| Mode | The message is in |
|---|---|
| [AM](#am) | the length of the arrow |
| [Narrow FM](#narrow-fm) | the speed at which it turns |
| [Wide FM, stereo](#wide-fm-in-stereo) | the speed, with several signals stacked in it |
| [RDS](#rds) | an angle that flips, inside the FM signal |
| [Single sideband](#single-sideband) | the arrow itself, seen from one side |
| [Morse](#morse-code-cw) | on or off |
| [DAB+](#dab) | the angle of 1536 carriers |
| [Wi-Fi](#wi-fi) | length and angle of 52 or more carriers |
| [Bluetooth](#bluetooth-low-energy) and [Logitech](#logitech-unifying) | the speed: a bit faster or slower |
| [Cable TV](#cable-tv) | one of 256 positions |
| [Test signals](#test-signals) | speed, length or on and off |
| [Aircraft, pagers and smart home radio](#aircraft-pagers-and-smart-home-radio) | short pulses, or the speed |

---

## AM

[![AM: The message is in the strength: 1. Pick the channel: In the middle the carrier, on both sides the sound. A filter removes the neighbours. 2. Measure the length: For every sample: how long is the I/Q arrow? Which way it points doesn't matter. 3. Remove the carrier: The constant part is taken away. The volume is set automatically. 4. Sound: What is left is the voice or the music itself.](assets/how/am.png)](assets/how/am.png)

**In short:** the louder the voice, the stronger the wave. So the app only has
to measure how long the arrow is. AM is the oldest way to send sound and still
used by aircraft, because two pilots who speak at once can both be heard.

**In the waterfall:** a steady vertical line, the carrier. The voice appears
on both sides of it, as a mirror image. When nobody speaks, only the line is
left.

[![AM: A steady vertical line, the carrier, with the voice as a mirror image on both sides.](assets/how/wf-am.png)](assets/how/wf-am.png)

<details markdown="1">
<summary>For the curious</summary>

- 96,000 samples a second, low-pass filter with the channel width you set.
- Envelope: the Windows app takes `√(I² + Q²)`. The Android app takes
  `I² + Q²`, which saves the root and adds a little distortion.
- The average is the carrier. It is subtracted, then an automatic gain control
  (AGC) keeps the volume even.
- Source:
  [AmDemodulator.kt](https://github.com/richtoy/Etherlark/blob/master/app/src/main/java/com/mantz_it/rfanalyzer/dsp/AmDemodulator.kt)

</details>

---

## Narrow FM

[![FM (narrow): The message is in the frequency: 1. Pick the channel: A filter keeps one radio channel, usually 12.5 or 25 kHz wide. 2. Compare two arrows: How far did the arrow turn since the last sample? A big turn is a high frequency, a small one a low. 3. Turn after turn: These turns, one after the other, already are the sound, with hiss. 4. Keep the voice: A filter removes everything above 3 kHz. Speech doesn't need it. 5. Sound: The strength never mattered, so crackling and fading are hardly heard.](assets/how/nfm.png)](assets/how/nfm.png)

**In short:** the voice pushes the frequency up and down a little. The app
compares each arrow with the one before: a big turn means a high frequency.
Changes in strength are ignored, and with them most of the crackling.

**In the waterfall:** a band about 10 kHz wide while somebody speaks. In a
pause it shrinks to a thin line, and it vanishes when the transmitter is
switched off.

[![Narrow FM: A band a few kilohertz wide that shrinks to a line when nobody speaks and is gone between transmissions.](assets/how/wf-nfm.png)](assets/how/wf-nfm.png)

<details markdown="1">
<summary>For the curious</summary>

- The turn is the angle of `x[n] · conj(x[n−1])`, divided by the greatest
  deviation. This is called a quadrature or polar discriminator.
- 96,000 samples a second, then an audio low-pass at 3 kHz.
- FM has a threshold: below about 10 dB of signal over the noise, the angle
  sometimes slips by a full turn. You hear these slips as clicks.
- Source:
  [FmDemodulator.kt](https://github.com/richtoy/Etherlark/blob/master/app/src/main/java/com/mantz_it/rfanalyzer/dsp/FmDemodulator.kt)

</details>

---

## Wide FM in Stereo

[![FM radio in stereo: One signal, four things inside: 1. Pick the station: About 200 kHz wide, sixteen times as much as a walkie-talkie. 2. Measure the turning: As with narrow FM, the turn from sample to sample is the message. But it is more than sound. 3. Look inside: Left plus right, a pilot tone at 19 kHz, left minus right, and the RDS data at 57 kHz. 4. Follow the pilot tone: The app locks onto the pilot and doubles it. That is the key to the hidden L-R part. 5. Add and subtract: Adding the two gives the left channel, subtracting the right. 6. Stereo sound: A treble filter undoes what the transmitter boosted. Without a pilot tone you hear mono.](assets/how/wfm-stereo.png)](assets/how/wfm-stereo.png)

**In short:** a broadcast station sends left plus right, so that an old mono
radio just works. The difference between left and right is hidden higher up,
where nobody can hear it. Stereo radios fetch it from there, helped by a pilot
tone. More about this mode: [FM Stereo, RDS and Station Scan](./fm-stations.md).

**In the waterfall:** a broad band with ragged edges that get wider and
narrower with the music. No other analog mode here is this wide.

[![Wide FM: A broad band that gets wider and narrower with the music, up to about 200 kilohertz.](assets/how/wf-wfm.png)](assets/how/wf-wfm.png)

<details markdown="1">
<summary>For the curious</summary>

What comes out of the discriminator is the *multiplex* (MPX), here at 192,000
samples a second:

| Part | Where | Share of the 75 kHz deviation |
|---|---|---|
| L+R (mono) | 30 Hz-15 kHz | up to 90 % |
| Pilot tone | 19 kHz | 8-10 % |
| L−R, on a suppressed carrier at 38 kHz | 23-53 kHz | up to 90 %, together with L+R |
| RDS | 57 kHz | 1.5-10 % |

- A phase-locked loop follows the pilot. Its doubled phase mixes L−R down to
  0 Hz. A phase error would mix left and right.
- L−R sits where FM noise is strongest. That's why a weak station hisses in
  stereo and is quiet in mono.
- De-emphasis: 50 µs in Europe, 75 µs in the Americas and South Korea.
- Source:
  [MpxDemodulator.kt](https://github.com/richtoy/Etherlark/blob/master/app/src/main/java/com/mantz_it/rfanalyzer/addon/fm/MpxDemodulator.kt),
  for Windows
  [mpx.rs](https://github.com/richtoy/Etherlark/blob/master/windows/src/dsp/mpx.rs)

</details>

---

## RDS

[![RDS: Text hidden in an FM station: 1. Pick 57 kHz: Above the sound, too high to hear, sits a weak data signal. It is shifted to 0 and filtered. 2. Plus or minus: The arrow only points one way or the other. A loop holds it on the horizontal axis. 3. Read the bits: 1187.5 bits a second. Each bit has two halves of opposite sign. The change between bits counts. 4. Check and repair: Four blocks make a group. Ten check bits in each show errors and repair small ones. 5. Name, text, time: A name arrives two letters at a time, so it takes a second or two to appear.](assets/how/rds.png)](assets/how/rds.png)

**In short:** next to the sound, many stations send a slow stream of bits. It
holds the station's name, the title of the song and the time. At about 1,200
bits a second it is thousands of times slower than Wi-Fi, but a name and a title
don't need more.

**In the waterfall:** usually nothing, because the music covers it. But when a
strong station is silent for a moment, zoom in: the pilot tone shows up as thin
lines 19 kHz from the middle, and RDS as slightly wider ones at 57 kHz. The
fainter lines are by-products of the two.

[![Wide FM in a pause: While the music pauses, thin lines remain: the carrier, the pilot tone at 19 and RDS at 57 kilohertz on both sides.](assets/how/wf-rds.png)](assets/how/wf-rds.png)

<details markdown="1">
<summary>For the curious</summary>

- 57 kHz is exactly three times the pilot, and 1187.5 bit/s is 57 kHz / 48.
- The app mixes with a fixed 57 kHz of its own. The signal is BPSK, so a Costas
  loop can correct what is left of the phase and frequency error. Many other
  receivers make the 57 kHz from the pilot, times three. Both ways work.
- A matched filter and an early-late gate find the middle of each bit.
- Bits are sent differentially: a change is a 1, no change is a 0. So it doesn't
  matter if the loop locks upside down.
- A block has 16 data bits and 10 check bits with an offset word (A, B, C, C',
  D) that also tells its place in the group.
- PI is the station's code, PS its name with 8 letters, RadioText has up to 64.
- Source:
  [RdsDemodulator.kt](https://github.com/richtoy/Etherlark/blob/master/app/src/main/java/com/mantz_it/rfanalyzer/addon/rds/RdsDemodulator.kt),
  [RdsBlockSync.kt](https://github.com/richtoy/Etherlark/blob/master/app/src/main/java/com/mantz_it/rfanalyzer/addon/rds/RdsBlockSync.kt),
  [RdsGroupParser.kt](https://github.com/richtoy/Etherlark/blob/master/app/src/main/java/com/mantz_it/rfanalyzer/addon/rds/RdsGroupParser.kt)

</details>

---

## Single Sideband

[![Single sideband (USB, LSB): Half a signal, all of the message: 1. Pick the channel: No carrier, and only one half of an AM signal: above (USB) or below (LSB) the tuned frequency. 2. Keep one side: I and Q know above from below. So a filter can remove the other side with everything in it. 3. Take I: With one side left, I alone is the sound. Q isn't needed any more. 4. Sound: Tuned a little off, the voice sounds like a duck. Tune until it sounds natural.](assets/how/ssb.png)](assets/how/ssb.png)

**In short:** an AM signal holds the voice twice, as a mirror image on each side
of a strong carrier. Single sideband sends one of the two and nothing else. All
the power goes into the voice, so radio amateurs reach other continents with the
power of a light bulb.

**In the waterfall:** ragged stripes about 2.5 kHz wide, with no line in the
middle and nothing at all in the pauses. The stripes are the overtones of the
voice. This is USB; LSB is its mirror image.

[![Single sideband (USB): Ragged stripes on one side of the tuned frequency only, without a carrier, and nothing in the pauses.](assets/how/wf-ssb.png)](assets/how/wf-ssb.png)

<details markdown="1">
<summary>For the curious</summary>

- A complex band-pass passes +200 Hz up to the channel width for USB, and the
  mirrored range for LSB. A filter with real weights couldn't tell the two
  sides apart.
- The real part of the result is the audio. An AGC follows, because without a
  carrier there is no reference for the volume.
- An error of 100 Hz in tuning shifts every tone by 100 Hz. Harmonies are lost,
  speech stays understandable.
- Source:
  [SsbDemodulator.kt](https://github.com/richtoy/Etherlark/blob/master/app/src/main/java/com/mantz_it/rfanalyzer/dsp/SsbDemodulator.kt)

</details>

---

## Morse Code (CW)

[![Morse code (CW): A carrier, switched on and off: 1. Pick the signal: Morse is so narrow that many stations fit where one voice would. 2. Filter very tightly: Only 100 to 600 Hz pass. Most of the noise is gone, so that very weak signals can be heard. 3. Make it a tone: A bare carrier is silent. Shifted by 750 Hz it becomes a tone you can hear. 4. Beeps: Your ear reads the letters. (The Windows app has a test mode that reads Morse, too.)](assets/how/cw.png)](assets/how/cw.png)

**In short:** the transmitter is only switched on and off. Because that needs so
little room, the filter can be very narrow and lets hardly any noise through.
This is why Morse gets through when a voice is long lost.

**In the waterfall:** thin lines, cut into short and long pieces. Read them
from the bottom up, because the newest line is at the top. Here the station in
the middle has just sent CQ, "calling anyone": `-.-. --.-`

[![Morse code: Thin vertical lines cut into short and long pieces, the dots and dashes. Three stations fit side by side.](assets/how/wf-cw.png)](assets/how/wf-cw.png)

<details markdown="1">
<summary>For the curious</summary>

- The noise that gets in is proportional to the filter's width. 100 Hz instead
  of 2,500 Hz lowers it by `10·log10(2500/100)` = 14 dB.
- The signal is mixed to +750 Hz, where the band-pass sits. The real part is the
  tone.
- Source:
  [CwDemodulator.kt](https://github.com/richtoy/Etherlark/blob/master/app/src/main/java/com/mantz_it/rfanalyzer/dsp/CwDemodulator.kt)

</details>

---

## DAB+

[![DAB+ digital radio: A dozen stations in one signal: 1. Take the whole block: Several stations share a flat block 1.5 MHz wide, the ensemble. 2. Find the beat: Ten times a second the transmitter is silent for a moment. There a new frame begins. 3. Split the carriers: 1536 slow carriers side by side. The Fourier transform (FFT) separates them all at once. 4. Compare with before: How far has each carrier turned since the last symbol? Four answers, so two bits each. 5. Repair the damage: The bits were sent shuffled, with extra ones. So scattered errors can be found and mended. 6. Pick your station: Only its part is decoded: sound (AAC), text and pictures. Too many errors and it goes silent.](assets/how/dab.png)](assets/how/dab.png)

**In short:** instead of one fast signal, DAB+ sends 1536 slow ones side by
side. An echo from a hill or a building arrives a moment later, but the symbols
are so long that this does little harm. Several transmitters can even share one
frequency. More about this mode: [DAB+ Digital Radio](./dab.md).

**In the waterfall:** a solid block, 1.5 MHz wide, with edges as if cut with a
knife. It is there day and night. The paler stripes come from an echo, which
weakens some of the carriers. The thin dark line is one of the short silences
between two frames.

[![DAB+: A solid block 1.5 megahertz wide with sharp edges that never changes. An echo makes part of it a little weaker.](assets/how/wf-dab.png)](assets/how/wf-dab.png)

<details markdown="1">
<summary>For the curious</summary>

- 2,048,000 samples a second. One symbol is 1 ms of signal plus a guard interval
  of 0.246 ms, which is a copy of its own end. The copy gives the fine frequency
  error, the null symbol the start of the frame.
- An FFT of 2048 points gives the carriers, 1 kHz apart.
- Modulation is π/4-DQPSK: `z[k] = x[k] · conj(previous x[k])` has the two bits
  in its quadrant. Unlike Wi-Fi, no channel estimate is needed.
- Bits are *soft*: a weak carrier gives a weak vote. The Viterbi decoder uses
  that.
- Two parts follow. The FIC holds the list of stations, the MSC the stations
  themselves, spread over 384 ms (time interleaving).
- DAB+ adds a Reed-Solomon code around superframes of 120 ms, then AAC. The
  older DAB uses MP2.
- Transmitter codes (TII) are hidden in the null symbol.
- Source:
  [nativedab](https://github.com/richtoy/Etherlark/tree/master/nativedab/src/main/cpp),
  the same decoder in both apps

</details>

---

## Wi-Fi

[![Wi-Fi (802.11a/g/n/ac/ax): Short bursts, many carriers: 1. Find the packets: The app takes 20 MHz at once and looks for sudden bursts of power. 2. Find the start: Each packet begins with a pattern known in advance. It gives the exact start and frequency. 3. Undo the room: Walls send echoes that turn and stretch the carriers. The known pattern shows how to correct it. 4. Repair the bits: Doubtful bits are worked out from their neighbours. A checksum then tells if all is right. 5. Read the label: Networks announce themselves about ten times a second. Encrypted contents stay closed.](assets/how/wifi.png)](assets/how/wifi.png)

**In short:** Wi-Fi uses many carriers side by side, too, but sends short
packets instead of a steady stream. Each packet starts with a known pattern, and
from it the app learns within millionths of a second how the room has distorted
the signal. The names of networks are sent openly, their traffic is encrypted
and stays so. More about this mode: [Wi-Fi](./wifi.md). The Windows app takes a
packet, and the signals of all other modes, apart step by step in its
[Microscope](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#microscope-inside-a-signal).

**In the waterfall:** horizontal bars across the whole channel, each of them a
packet. When somebody loads a page, they come thick and fast. The thin vertical
line in the middle comes from the receiver itself.

[![Wi-Fi: Horizontal bars across the whole channel, each a packet, with gaps between them. The new format has a flat top, the old one is strongest in the middle.](assets/how/wf-wifi.png)](assets/how/wf-wifi.png)

<details markdown="1">
<summary>For the curious</summary>

- 20,000,000 samples a second. A symbol takes 4 µs, that is 64 samples plus a
  guard interval of 16.
- The short training field repeats every 0.8 µs. That regularity marks a packet.
  The long one gives timing, fine frequency and the channel: `H[k] = received /
  known` for each carrier, and every later symbol is divided by it.
- Four pilot carriers in each symbol correct what is left of the phase error.
- BPSK to 64-QAM with soft bits, de-interleaving, Viterbi (K = 7, 133/171),
  descrambling, CRC-32.
- Only the older 802.11a/g format is read, in which networks announce
  themselves. For newer packets (n, ac, ax) the app reads the first header and
  gets the length from it.
- Source:
  [wifi.rs](https://github.com/richtoy/Etherlark/blob/master/nativewireless/rust/src/wifi.rs),
  [ofdm.rs](https://github.com/richtoy/Etherlark/blob/master/nativewireless/rust/src/ofdm.rs)

</details>

### The Old Way

[![Wi-Fi, the old way (802.11b): One bit, spread over eleven: 1. Find the packets: Many 2.4 GHz networks still use this slow way to announce themselves, as it reaches far. 2. Know the pattern: Each bit is sent as eleven quick steps, forwards for one value and upside down for the other. 3. Slide and compare: Where the pattern fits, a peak stands out of the noise. So even very weak signals can be read. 4. Read the label: The peaks give the bits, a checksum confirms them. The app reads 1 and 2 Mbit/s.](assets/how/wifi-b.png)](assets/how/wifi-b.png)

At 2.4 GHz many networks still announce themselves in the format of 1997, so
that every device can hear them. Each bit is spread over eleven steps. Someone
who knows the pattern can add them up again, while noise adds up to nothing.

<details markdown="1">
<summary>For the curious</summary>

- 11 million chips a second with the Barker code `+−++−+++−−−`. Correlating with
  it gains `10·log10(11)` = 10.4 dB.
- DBPSK for 1 Mbit/s, DQPSK for 2 Mbit/s. The PLCP header has a CRC-16, the
  packet a CRC-32.

</details>

---

## Bluetooth Low Energy

[![Bluetooth Low Energy: Devices that announce themselves: 1. Listen beside it: The radio is tuned 5 MHz off, so that its own spike stays out of the way. 2. High or low: The frequency goes a little up for a 1 and down for a 0, a million times a second. 3. Find the start: All announcements begin with the same 32 bits. The app looks for them in the stream. 4. Unmix and check: The bits were scrambled in a way everybody knows. A checksum proves that they are right. 5. Who is there: Name, maker and services, as far as the device tells them.](assets/how/ble.png)](assets/how/ble.png)

**In short:** headphones, watches and trackers call "I'm here" several times a
second on three fixed channels. The app listens to one of them at a time. It is
FM again, only that the frequency has just two values, for 0 and 1. More about
this mode: [Bluetooth and Logitech](./bluetooth.md).

**In the waterfall:** short dashes, always on the same frequency and at
irregular times. Two in the same place needn't come from the same device: they
all share this channel.

[![Bluetooth Low Energy: Short dashes, all at the same frequency, at irregular times. The thin line in the middle comes from the receiver.](assets/how/wf-ble.png)](assets/how/wf-ble.png)

<details markdown="1">
<summary>For the curious</summary>

- GFSK, 1 Mbit/s, about ±250 kHz. The advertising channels 37, 38 and 39 are at
  2402, 2426 and 2480 MHz, in the gaps between the usual Wi-Fi channels.
- The SDR runs at 20,000,000 samples a second, tuned 5 MHz below. After mixing
  and filtering, four samples per bit are left. The decoder tries all four
  positions in time.
- The address of all announcements is `8E89BED6`. After it, the bits are
  whitened with a sequence that depends on the channel. A CRC-24 confirms them.
- Source:
  [ble.rs](https://github.com/richtoy/Etherlark/blob/master/nativewireless/rust/src/ble.rs)

</details>

### Connections

[![Bluetooth connections: Mice, keyboards and watches in use: 1. Watch ten channels: Connected devices jump between 37 channels. The app watches ten of them at once. 2. Catch the meetings: At regular times both sides meet for a moment. About one meeting in four falls into the ten. 3. Work out the address: Each connection has its own start value for the checksum. Two packets that give the same one confirm it. 4. The facts, no contents: How often they meet, how fast and how strong. What is sent stays encrypted and is dropped.](assets/how/ble-connections.png)](assets/how/ble-connections.png)

Once two devices are connected, they hop from channel to channel and use an
address of their own. The app doesn't follow them. It watches ten channels and
collects what lands there. What the devices say to each other is encrypted, and
the app throws it away.

**In the waterfall:** a few short dashes, each on another channel. Most
meetings happen outside the part you see, or between two lines of the
waterfall.

[![Bluetooth connections: Short dashes scattered over the whole width, each time on another channel.](assets/how/wf-ble-connections.png)](assets/how/wf-ble-connections.png)

<details markdown="1">
<summary>For the curious</summary>

- Ten channels, 2 MHz apart, are decoded at the same time, at 1 and 2 Mbit/s.
- The CRC of a connection starts with a random 24-bit value. Run backwards from
  a received packet, the CRC gives this value. If two packets with the same
  address on different channels give the same value, the connection is real.
- The spacing of the packets gives the connection interval. 7.5 ms is typical of
  mice and keyboards.
- Source:
  [bleconn.rs](https://github.com/richtoy/Etherlark/blob/master/nativewireless/rust/src/bleconn.rs)

</details>

---

## Classic Bluetooth

[![Classic Bluetooth: Headphones and car kits: 1. Catch the hopper: It jumps over 79 channels, 1600 times a second. The app watches about 20 and catches a quarter. 2. Know the start: Every packet starts with a word made from part of the address. A match is hardly ever chance. 3. Guess the clock: The header is mixed with a clock the app doesn't know. It tries all 64. Later packets show the right one. 4. What is going on: Part of the address, the kind of packets, and what they are likely used for. No contents.](assets/how/bt-classic.png)](assets/how/bt-classic.png)

**In short:** music travels over the older kind of Bluetooth, which hops over 79
channels, 1600 times a second. The app can't know where it goes next, but it can
listen to a quarter of the channels at once and catch what comes by.

**In the waterfall:** confetti. Many short dashes, 1 MHz wide, are scattered
over the whole width. Here somebody is listening to music. The
[Windows guide](https://github.com/richtoy/Etherlark/blob/master/windows/README.md)
has a picture of a real one.

[![Classic Bluetooth: Many dashes 1 megahertz wide, scattered like confetti over the whole width.](assets/how/wf-bt-classic.png)](assets/how/wf-bt-classic.png)

<details markdown="1">
<summary>For the curious</summary>

- A polyphase filter bank splits 20 MHz into 1 MHz channels at 2,000,000 samples
  a second each, about 20 of them usable.
- The 64-bit sync word is made from the lower 24 bits of the address (LAP).
- The header is sent three times (majority vote) and whitened with 6 bits of the
  clock, which the app doesn't know. Its checksum starts from the next 8 bits of
  the address (UAP). Run backwards, it gives exactly one UAP for each of the 64
  clock values. So there are 64 candidates, not 64 × 256.
- One packet can't tell which of them is right. With each further packet, the
  app moves all 64 clocks on by the time that has passed and counts which still
  give the same UAP, and a packet type that fits the length of the packet. The
  length is needed, because one wrong clock value always passes the checksum,
  too.
- Types such as 2-DH5 in quick succession point to music.
- Source:
  [btclassic.rs](https://github.com/richtoy/Etherlark/blob/master/nativewireless/rust/src/btclassic.rs)

</details>

---

## Logitech Unifying

[![Logitech Unifying: Older wireless mice and keyboards: 1. Watch six channels: A mouse stays on one of 24 channels. The app watches six at once and goes round. 2. Find the bursts: First a bare carrier for 48 millionths of a second, then the packet at 2 Mbit/s. 3. Let the checksum decide: There is no fixed start word. Only a packet whose checksum fits is believed. 4. What kind, not what: Mouse or keyboard, how often and how strong. Keys and movements are thrown away.](assets/how/logitech.png)](assets/how/logitech.png)

**In short:** mice and keyboards with the orange star don't use Bluetooth but a
system of their own. The app shows that they are there and how well they are
received. What is typed or moved is thrown away inside the decoder and never
shown. Newer devices with the green Logi Bolt logo use Bluetooth Low Energy, so
they appear under [Connections](#connections).

**In the waterfall:** short dashes, 2 MHz wide, one below the other. Unlike
Bluetooth, a mouse stays on its channel as long as nothing disturbs it. When
you let go of it, the dashes stop.

[![Logitech Unifying: Short dashes 2 megahertz wide, one below the other on a single channel, only while the mouse moves.](assets/how/wf-logitech.png)](assets/how/wf-logitech.png)

<details markdown="1">
<summary>For the curious</summary>

- GFSK at 2 Mbit/s in the format of the Nordic nRF24 chips (Enhanced
  ShockBurst), 24 channels between 2405 and 2474 MHz, 3 MHz apart.
- Six band-pass filters run in parallel, each at 4,000,000 samples a second.
- A packet has a preamble, a 5-byte address, 9 control bits, 0 to 32 bytes and a
  CRC-16. As the address isn't known beforehand, every possible start is tried
  and the CRC decides.
- Source:
  [logitech.rs](https://github.com/richtoy/Etherlark/blob/master/nativewireless/rust/src/logitech.rs)

</details>

---

## Cable TV

[![Cable TV (Windows app): Eight bits in every symbol: 1. Pick a channel: A cable carries dozens of these 8 MHz blocks. Each holds a dozen stations. 2. Clean it up: An adaptive filter learns to undo echoes from the cable, until 256 points appear. 3. Read the points: Each point stands for eight bits. They are close together, so it takes a very clean signal. 4. Repair the packets: Every packet carries 16 extra bytes that can repair up to eight wrong ones. 5. Sort the packets: Labels tell which packet belongs to which station. The app lists them and plays free radio.](assets/how/catv.png)](assets/how/catv.png)

**In short:** a cable is quiet and undisturbed, so very many bits fit into each
symbol. The arrow has 256 possible ends, and the app has to tell neighbours
apart that are only a few percent of its length away from each other. This mode
is in the
[Windows app](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#catv-mode-hackrf-cable-tv)
only. It shows signal quality and lists stations, and plays radio that is sent
unencrypted. It doesn't show television.

**In the waterfall:** solid blocks, 8 MHz apart, with narrow dark gaps between
them. They look much like DAB+, only wider and without an end.

[![Cable TV: Solid blocks side by side that never change, with narrow dark gaps between them.](assets/how/wf-catv.png)](assets/how/wf-catv.png)

<details markdown="1">
<summary>For the curious</summary>

- DVB-C with 6.9 million symbols a second, 8 bits each: 55 Mbit/s before error
  correction, 51 after it.
- The symbol rate shows up as a line in the spectrum of `|x|²`, the carrier as a
  line in that of `x⁴`. So both are found without knowing any data.
- A timing loop (Gardner) and an equaliser with 64 taps follow. The equaliser
  first pulls the points onto rings (CMA). Then it steers by the nearest point.
- MER is the quality in dB: the size of the pattern compared with the spread of
  its points. 256-QAM needs about 28 dB or more.
- A de-interleaver (I = 12) spreads bursts of errors. Reed-Solomon (204,188)
  repairs up to 8 bytes in each packet.
- The received phase jumps by 6 to 20 degrees many times a second, for a few
  millionths of a second. That turns the whole pattern, and points land in the
  wrong place. The packets that did arrive show what was sent around such a
  jump, so the app can find it, turn the pattern back and decode again.
- What is still damaged isn't played, because it would chirp. The app fills the
  hole with the sound just before and after it.
- Source:
  [windows/src/catv](https://github.com/richtoy/Etherlark/tree/master/windows/src/catv)

</details>

---

## Test Signals

[![Test signals (Windows app): How simple remote controls work: 1. Two frequencies: A small transmitter jumps between two frequencies: one stands for 0, one for 1 (FSK). 2. Follow the frequency: The turn from sample to sample shows where it is right now, just as in FM. 3. Find the best moment: Many symbols drawn on top of each other look like an eye. The bit is read where it is widest. 4. Find the frame: A known pattern marks the start. Then come the length, the message and a checksum. 5. The message: The same page also reads signals that change their strength (OOK, ASK) and Morse.](assets/how/lab.png)](assets/how/lab.png)

**In short:** many simple devices, such as weather sensors and door bells, work
like this. The LAB page of the
[Windows app](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#lab-mode-test-signals)
reads the signals of a small
[test transmitter](https://github.com/richtoy/esp32-adf4351-lab) you can build
yourself. It is a good place to see each step of a digital receiver.

**In the waterfall:** with FSK, two parallel lines, one for 0 and one for 1.
They come and go together, once for each transmission. With OOK there is only
one line.

[![Test signal (2-FSK): Two parallel lines, one for 0 and one for 1, that come and go together with each transmission.](assets/how/wf-lab.png)](assets/how/wf-lab.png)

<details markdown="1">
<summary>For the curious</summary>

- 192,000 samples a second. FSK uses the frequency from sample to sample, OOK,
  ASK and Morse the strength in dB.
- An average over half a symbol lowers the noise. The clock follows the moments
  at which the signal changes.
- How to read the eye in the picture: [Eye Patterns](./advanced.md#eye-patterns).
- With four levels, a symbol holds two bits, in Gray order: 00, 01, 11, 10.
  Neighbours differ in one bit only, so a small error costs one bit, not two.
- Frame: `AA AA AA AA`, sync word `2D D4`, length, message, CRC-16.
- Source:
  [lab.rs](https://github.com/richtoy/Etherlark/blob/master/windows/src/dsp/lab.rs)

</details>

---

## Aircraft, Ships, Pagers and Smart Home Radio

These modes are [only on the PC](./windows-modes.md).

| Mode | How the message is sent | How the app knows that it read it right |
|---|---|---|
| [Aircraft (ADS-B)](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#ads-b-mode-aircraft) | Pulses at 1090 MHz. Each bit takes one microsecond, and a pulse in its first or second half tells 1 from 0. | A checksum of 24 bits |
| [Ships (AIS)](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#ais-mode-ships) | The frequency jumps between two values at 162 MHz, 2.4 kHz to either side, with soft edges. A jump means 0, no jump means 1. | A checksum of 16 bits, and a length that fits the kind of message |
| [Pagers (FLEX, POCSAG)](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#pager-mode-flex-and-pocsag) | The frequency jumps between two values, or four for the faster kinds of FLEX. | Spare bits in every word, which also repair errors |
| [Smart home radio](https://github.com/richtoy/Etherlark/blob/master/windows/README.md#smart-home-radio-at-868-mhz) | The frequency jumps between two values, 20 to 29 kHz to either side. | A checksum in every message |

The last three are read like the [test signals](#test-signals) above: follow the
speed of the arrow, find the start of the message and decide each bit.

---

## Things to Try

- Record a minute of I/Q data ([Recording](./recording.md)) and play it back in
  different modes. The numbers stay the same, only the way they are read
  changes.
- Listen to an AM station on shortwave in the USB mode. If you tune exactly, it
  sounds right. A little off, the carrier turns into a whistle.
- Watch the waterfall at 2.4 GHz with a HackRF while a microwave oven runs.
