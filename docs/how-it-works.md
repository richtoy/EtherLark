# How It Works

[Manual contents](./index.md)

Radio signals are all around you, and you can't see or hear any of them. This
page shows how a small USB radio and some software make them visible and audible.
You need no knowledge of radio to follow it.

Each section starts simple. On a phone, tap a picture to see it larger. If you
want the numbers and formulas, open **For the curious** at its end. The scripts
that draw the pictures are in
[tools/diagrams](https://github.com/richtoy/Etherlark/tree/master/tools/diagrams).

---

## The Whole Picture

[![From the air to your screen: The antenna hears everything at once. The SDR amplifies, tunes and measures a slice of the spectrum. Its output is I/Q data, two numbers for each moment. From it the app makes the spectrum, sound, text, digital radio, network lists and measurements.](assets/how/overview.png)](assets/how/overview.png)

An ordinary radio is built for one purpose: an FM radio plays FM, a Wi-Fi
adapter speaks Wi-Fi. A **software defined radio (SDR)** doesn't know what it is
receiving. It measures the radio waves and passes the numbers on. What they mean
is decided by software, so one receiver can be an FM radio now and a Wi-Fi
scanner a second later.

Think of a microphone in a busy café. It records everything: voices, music, the
coffee machine. The recording is one stream of numbers, and yet your brain can
follow a single voice in it. The SDR is the microphone. Etherlark is the part
that listens for one voice.

<details markdown="1">
<summary>For the curious: how much data is that?</summary>

| SDR | Samples a second | Bits for I and for Q | Data a second |
|---|---|---|---|
| RTL-SDR | up to about 2.4 million | 8 | 4.8 MB |
| HackRF | up to 20 million | 8 | 40 MB |

The number of samples a second is also the width of the slice you see: 20
million samples a second show 20 MHz of the spectrum. That is why Wi-Fi, which
is 20 MHz wide, needs a HackRF, while an RTL-SDR is enough for FM and DAB+.

With 8 bits, the loudest signal that can be measured is about 48 dB above the
smallest step (`20·log10(256)`). What limits a receiver is the noise that
rounding to these steps makes: a sine wave at full level is about 50 dB above it
(`6.02·8 + 1.76`). That is for the whole width at once. The FFT spreads the noise
over thousands of lines, and so shows signals far below that.

</details>

---

## The Output of the SDR: I/Q Data

[![What is I/Q data?: Each sample is an arrow, drawn with two numbers: 1. One sample is an arrow: I tells how far it points right, Q how far it points up. Together: a length and a direction. 2. The arrow turns: A steady radio wave makes it turn at a steady speed. I and Q are its shadows on the two axes. 3. Why two numbers?: The turning direction tells above from below the tuned frequency. One number alone could not. 4. Three things to change: Every transmitter changes the length, the speed or the angle to send its message.](assets/how/iq.png)](assets/how/iq.png)

For every moment, the SDR delivers two numbers, **I** and **Q**. Together they
describe an arrow, like the hand of a clock. All that a radio wave can do shows
up in this arrow:

- The wave gets stronger: the arrow gets **longer**.
- The frequency goes up: the arrow **turns faster**.
- The wave is shifted in time: the arrow **points somewhere else**.

<details markdown="1">
<summary>For the curious: the mathematics</summary>

I and Q are the real and the imaginary part of a complex number:

`x[n] = I[n] + j·Q[n] = A[n] · e^(j·φ[n])`

- Strength: `A = √(I² + Q²)`
- Phase: `φ = atan2(Q, I)`
- Frequency, compared with the tuned one: `f = (φ[n] − φ[n−1]) · fs / 2π`,
  where `fs` is the sample rate

I stands for *in phase*, Q for *quadrature*: the SDR compares the wave with its
own oscillator, once directly and once shifted by a quarter of a turn. Because a
clockwise turn differs from an anticlockwise one, frequencies below and above
the tuned one stay apart.

The spike you often see exactly in the middle of the spectrum is a small error
of the SDR: a constant voltage on I and Q, an arrow that doesn't turn.

</details>

---

## How a Message Gets onto a Radio Wave

[![Six ways to send a message: AM: The strength; used by shortwave, aircraft. FM: The frequency; used by radio, walkie-talkies. FSK: One frequency for 1, one for 0; used by Bluetooth, sensors. PSK: The angle jumps; used by RDS, satellites. QAM: Strength and angle together; used by cable TV, fast Wi-Fi. OFDM: Many slow carriers at once; used by DAB+, Wi-Fi, 4G and 5G.](assets/how/modulation.png)](assets/how/modulation.png)

A steady wave carries no message. The transmitter has to change it, and there is
only the arrow to change: its length, its speed or its angle. This is called
**modulation**. The receiver has to do the reverse, the **demodulation**.

- **Analog** signals follow the voice or the music directly.
- **Digital** signals jump between a few agreed states. Each state is called a
  **symbol** and stands for one or more bits.

<details markdown="1">
<summary>For the curious: why not always use the fastest?</summary>

More states carry more bits per symbol, but they are closer together, so less
noise is enough to confuse them. Typical values for the signal over the noise:

| Modulation | Bits per symbol | Needs about | Used by |
|---|---|---|---|
| 2 states (BPSK) | 1 | 7-10 dB | RDS, slowest Wi-Fi |
| 4 states (QPSK) | 2 | 10-13 dB | DAB+ |
| 64 states (64-QAM) | 6 | 22-26 dB | fast Wi-Fi |
| 256 states (256-QAM) | 8 | 28-32 dB | cable TV, faster Wi-Fi |

[![Same noise, more states: With the signal 22 dB above the noise, before error correction. 4 states (QPSK): no errors. 16 states (16-QAM): no errors. 64 states (64-QAM): 0.9% wrong. 256 states (256-QAM): 29% wrong.](assets/how/noise.png)](assets/how/noise.png)

These are rough values without error correction. With it, several dB less are
enough.

**And below the noise?** Two well-known modes work with a signal that is a
hundred times *weaker* than the noise, about -20 dB:
[FT8](./ft8.md), with which radio amateurs cross oceans, and
[LoRa](./lora.md), which carries sensor readings over kilometres. (Etherlark
doesn't decode them.) They pay with time:

| Mode | Works down to about | Noise measured in | Bits a second |
|---|---|---|---|
| FT8 | -20 dB | 2,500 Hz | 6 |
| LoRa, slowest usual setting (SF12) | -20 dB | 125 kHz | 293 |

- **The noise bandwidth matters.** FT8 is only 50 Hz wide, but its values are
  given for 2,500 Hz, the width of a voice channel. In its own 50 Hz, the same
  signal is at about -3 dB. LoRa really is 125 kHz wide and spreads each symbol
  over all of it.
- **Fewer bits, more energy for each.** Compared per bit, both need about 6 dB
  (`-20 + 10·log10(bandwidth / bits a second)`), not much less than the BPSK in
  the table above. Part of that small gain is error correction. The rest of the
  "miracle" is patience: FT8 takes 13 seconds for one short message.

</details>

---

## Choosing One Signal: Tuning in Software

[![Tuning in software: How one station is cut out of the I/Q data: 1. Everything in the slice: The I/Q data holds all signals in the slice. You choose one with the channel frequency. 2. Shift it to the middle: Each arrow is turned back a little. This moves the whole spectrum until your station is at 0 Hz. 3. Filter: A digital filter keeps the channel and throws its neighbours away. 4. Fewer samples: A narrow signal needs fewer samples: from millions down to 48,000 to 192,000 a second. 5. On to the demodulator: What is left is one clean signal. Now its message can be read, in a way that depends on the mode.](assets/how/tuning.png)](assets/how/tuning.png)

When you move the channel in the spectrum, the SDR isn't touched. The app shifts
the numbers instead, and cuts out the part you want. The same I/Q data could be
used for several stations at once.

<details markdown="1">
<summary>For the curious: mixing, filtering, decimation</summary>

- **Shift:** multiply with an arrow that turns the other way,
  `y[n] = x[n] · e^(−j·2π·f·n/fs)`. A signal at the frequency `f` lands at 0 Hz.
- **Filter:** each output sample is a weighted sum of its neighbours (an FIR
  filter). The weights decide which frequencies survive.
- **Fewer samples:** a channel that is `B` wide needs only a little more than
  `B` samples a second. The filter has to come first. Otherwise signals from
  outside fold into the channel (*aliasing*).

The app uses 96,000 samples a second for AM and narrow FM and 192,000 for wide
FM. Source:
[Scheduler.kt](https://github.com/richtoy/Etherlark/blob/master/app/src/main/java/com/mantz_it/rfanalyzer/analyzer/Scheduler.kt),
[Resampler.kt](https://github.com/richtoy/Etherlark/blob/master/app/src/main/java/com/mantz_it/rfanalyzer/analyzer/Resampler.kt).

</details>

---

## The Picture on the Screen: Spectrum and Waterfall

[![Spectrum and waterfall: How the picture on the screen is made: 1. Take a short piece: A few thousand samples in a row, with all signals on top of each other. 2. Fade the ends: Both ends are faded out, so that the cut itself doesn't show up as a false signal. 3. Sort by frequency: The Fourier transform (FFT) asks for each frequency: how much of this is in there? 4. Show it in decibels: Strong signals are millions of times stronger than weak ones. The dB scale shows both. 5. Line after line: Each new line pushes the older ones down, colour shows strength: that is the waterfall.](assets/how/spectrum.png)](assets/how/spectrum.png)

A prism splits white light into its colours. The **Fourier transform (FFT)** does
the same with the I/Q data: it splits the mixture into its frequencies. The
**spectrum** shows how strong each one is right now, the **waterfall** how that
changed over the last seconds.

With a little practice you recognise signals by their shape.
[How the Demodulators Work](./how-demodulators-work.md) shows how each mode
looks, and the
[Demodulation page](./demodulation.md#demodulation-mode-characteristics) has
pictures of real signals.

<details markdown="1">
<summary>For the curious: how fine can it get?</summary>

The FFT turns `N` samples into `N` frequencies, so the lines are `fs / N` apart.
With 2 million samples a second and an FFT size of 16,384 this is 122 Hz.
Doubling `N` also lowers the noise by 3 dB per line, while a steady carrier
keeps its height. Weak carriers then stand out. The price is time: `N` samples
take `N / fs` seconds to arrive, so short signals blur.

Levels are given in dBFS, decibels below the strongest signal that the SDR can
measure. See [Additional Information](./advanced.md).

</details>

---

## Go On

Now that you know the arrow, every mode of the app can be explained in four to
six steps: [How the Demodulators Work](./how-demodulators-work.md).

Or try it. The [Quick Start](./quickstart.md) takes you to your first FM
station.
