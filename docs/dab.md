# DAB+ Digital Radio

[Manual contents](./index.md)

The **DAB+** mode receives digital radio between 174 and 240 MHz. Several
stations share one signal, called an **ensemble**, so each channel brings a
list of stations. The older DAB format is played too.

How it works, in pictures: [DAB+](./how-demodulators-work.md#dab).

---

## Getting Started

1. Start your SDR. It must deliver at least 2.048 MSps. An RTL-SDR and a HackRF
   both do.
2. Choose **DAB+** in the [Demodulation tab](./demodulation.md).
3. Set the gain. On an RTL-SDR switch AGC off and use 30-40 dB. On a HackRF
   start with amp on, LNA 24 dB and VGA 40 dB.
4. Tap **Scan** to search all channels, or pick one in the channel menu.
5. Tap a station to hear it.

<p align="center"><a href="./assets/phone-dab.png"><img src="./assets/phone-dab.png" alt="DAB+ on a phone: channel 12C with NPO Klassiek playing, its picture and text, and the nine stations of the ensemble" width="380px"></a></p>

*DAB+ on a phone: the station playing at the top, all stations of the ensemble below it.*

[![DAB+ in the Windows app: channel 12C, with a station playing and its picture](assets/rfa-dab.jpg)](assets/rfa-dab.jpg)

*DAB+ in the Windows app. The wide block in the spectrum is one ensemble, with nine stations in it.*

After a scan, the ensembles found are at the top of the channel menu, with the
number of stations in each. The scan skips the channels 10N, 11N and 12N, which
are rarely used and can only be chosen by hand.

An ensemble that a new scan doesn't hear stays in the menu, in grey, because weak
ones come and go. **Forget the ones not heard** in the same
menu removes them.

---

## What You See

- **Status line**: whether the receiver is in step with the ensemble (sync), the
  **SNR**, and the **FIC**, which is the share of the station list data that
  arrives without errors.
- **Station card**: name, sound format, bit rate and programme type. Many
  stations also send text, such as the song title, and pictures.
- **Audio line**: how many frames arrive intact (frames), can be repaired (RS)
  and can be played (AAC). Lost frames are heard as gaps.

As a guide, an SNR of **10 dB or more** gives sound without gaps. Between 5 and
10 dB the station list often appears, but the sound breaks up. Digital radio
doesn't get noisy the way FM does: it plays, stutters or stays silent.

---

## Details

**Details** opens four pages:

| Page | Contents |
|---|---|
| **Playing** | The station with its large picture and text |
| **Services** | All stations of the ensemble with bit rate, format, protection and language |
| **Ensemble** | Name, ID and time of the ensemble, and how its capacity is divided among the stations |
| **Signal** | SNR, frequency offset, error rates, input rate and level, the constellation and the transmitters |

The **constellation** shows the received signal as dots. Four separate groups,
as clouds or short arcs, mean good reception. One smeared ring or cloud means
poor reception.

**Transmitters (TII)** lists the transmitters you hear by number. In DAB many
transmitters send the same ensemble on the same frequency. This needs a good
signal and takes a while.

<p align="center"><a href="./assets/phone-dab-details.png"><img src="./assets/phone-dab-details.png" alt="DAB+ details on a phone, Signal page: SNR 17 dB, every quality value at 100 %, four arcs in the constellation and the list of transmitters" width="380px"></a></p>

*The Signal page on a phone, with good reception (three transmitter numbers covered).*

[![DAB+ details, Signal page: four separate arcs in the constellation and two transmitters](assets/rfa-dab-signal.jpg)](assets/rfa-dab-signal.jpg)

*Good reception, in the Windows app: four separate arcs, and every value at 100 %.*

---

## If It Doesn't Play

Without sync, a line shows what reaches the decoder: the input rate, the level
and the samples dropped. Values that are a problem are red.

| What you see | What to try |
|---|---|
| Input rate below 2.05 Msps | Choose a higher sample rate in the Source tab. |
| Samples dropped | The device is too slow or the USB connection is poor. Close other apps, use a better cable. |
| No DAB signal on a channel | Nothing is sent there, or it is too weak. Try the scan. |
| Stations listed but silent or stuttering | The signal is too weak or disturbed. Move the antenna a little, away from computers, screens and their cables. Even 15 cm can help. |
| All channels poor on an RTL-SDR | Switch AGC off and set the gain by hand. |

DAB is sent upright (vertically polarised), so stand the antenna upright too.
About 35 cm is a good length for a simple rod. See [typical antennas for
DAB+](./antennas.md#dab).
