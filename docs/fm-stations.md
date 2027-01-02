# FM Stereo, RDS and Station Scan

[Manual contents](./index.md)

In the **FM (wide)** mode, this fork plays broadcast stations in stereo, reads
their **RDS** data (station name, radio text and more) and can scan the whole
band for stations. All of it runs inside the app, without the Digital
Extension.

How it works, in pictures: [stereo](./how-demodulators-work.md#wide-fm-in-stereo)
and [RDS](./how-demodulators-work.md#rds).

---

## Getting Started

1. Start your SDR and choose **FM (wide)** in the
   [Demodulation tab](./demodulation.md).
2. Switch on **Stereo & RDS**.
3. Tune to a station, or tap **Scan FM band** to find all of them.

The name of the station usually appears within a few seconds. RDS needs a
reasonably strong signal.

Good gains to start with: on a HackRF amp on, LNA 24 dB and VGA 30 dB; on an
RTL-SDR 20-28 dB. More gain can overload the receiver, which shows as stations
that appear in several places.

---

## Settings

- **Stereo**: switch it off if a weak station hisses. It then plays in mono,
  and RDS still works.
- **De-emphasis**: transmitters raise the high notes and the receiver lowers
  them again. Choose **50 µs** in Europe and most other countries, **75 µs** in
  the Americas. The wrong choice sounds too sharp or too dull.
- **RDS Programme Types**: Europe and North America use different lists of
  programme types.

---

## Scanning for Stations

**Scan FM band** first measures 87.5-108 MHz, and then visits every signal it
found to check it for stereo and RDS. This takes a few minutes, and the screen
stays on meanwhile. It needs a live SDR, not a recording.

<p align="center"><a href="./assets/phone-fm-stations.png"><img src="./assets/phone-fm-stations.png" alt="FM stations on a phone: 11 stations, all in stereo and with RDS, with 98.7 MHz playing" width="380px"></a></p>

*The station list on a phone.*

[![FM stations in the Windows app after a scan: 20 stations, 9 with RDS](assets/rfa-fm-stations.jpg)](assets/rfa-fm-stations.jpg)

*The list after a scan in the Windows app.*

After the scan:

- **◀** and **▶** go to the previous and next station.
- Tap a station in the list to listen to it.
- Each line shows the frequency, the name, stereo or mono, and the signal over
  the noise.
- **✎** opens a station's details. You can give it a name of your own there, or
  delete it.
- **Show weak stations** also lists stations without usable RDS that are less
  than 20 dB above the noise. They are hidden at first.
- **Copy CSV** copies the list for a spreadsheet.
- **Clear** removes the list, including the names you gave.

The list is kept when the app is closed. A new scan updates it and keeps your
own names.

---

## RDS Details

The [Digital tab](./digital-tab.md) shows the current station's name and radio
text, and a list of the stations heard. Below the name is the **RDS signal**
panel:

| Value | Meaning |
|---|---|
| **BLER** | Share of data blocks with errors. Under 5 % is good; above 25 % names and texts have gaps. |
| **Groups/s** | Data groups received per second. About 11 is everything the station sends. |
| **Corrected**, **Uncorrected** | Blocks with errors that could or could not be repaired. |
| **Pilot** | The 19 kHz tone that marks a stereo programme. |
| **RDS injection** | How strongly the station sends its RDS signal. |
| **Peak dev.** | How far the station's frequency swings. Broadcasters normally stay within 75 kHz. |

Open the station's **Details** for more: the country and language, the long
station name, the song title and artist where the station sends them
separately, a count of the kinds of groups received, and the
**MPX spectrum**. This last picture shows the parts of an FM signal: mono sound
below 15 kHz, the pilot at 19 kHz, the stereo part around 38 kHz and RDS at
57 kHz.

[![RDS of NPO Klassiek in the Windows app: station name, text, signal values and details](assets/rfa-fm-rds.jpg)](assets/rfa-fm-rds.jpg)

*RDS of a strong station in the Windows app: the station panel on the right, the details in the window.*

[RDS (Broadcast FM)](./rds.md) explains what the fields mean and how traffic
messages work.

---

## If Something Is Missing

| What you see | What to try |
|---|---|
| Sound but no name | The signal is too weak for RDS, or the station has none. Try a better antenna. |
| Hiss in stereo | Switch **Stereo** off. |
| The same station in several places | Lower the gain. |
| Few stations in the scan | Raise the gain a little, switch on **Show weak stations**, or use a longer antenna (75 cm is a good length, see [typical antennas](./antennas.md#fm-radio)). |
