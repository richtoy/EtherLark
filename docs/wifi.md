# Wi-Fi

[Manual contents](./index.md)

The **WiFi** mode listens to Wi-Fi channels and shows which networks and devices
are around, how strong they are, and how busy each channel is. It helps to find
a free channel for your own router, or to see why a network is slow. It needs a
[HackRF](./decoders.md#what-you-need) and only receives: it never joins a
network or sends anything.

How it works, in pictures: [Wi-Fi](./how-demodulators-work.md#wi-fi).

---

## Getting Started

1. Choose the HackRF in the Source tab and press **Start**.
2. Choose **WiFi** in the [Demodulation tab](./demodulation.md).
3. Tap **2.4 GHz** or **5 GHz**.
4. Open **Details**, then **Channels**, and tap **Use recommended** next to the
   gains (amp on, LNA 32 dB, VGA 20 dB). This is only needed once.
5. Leave **Scan all channels** on to see the whole band, or pick a channel to
   stay on it.

<p align="center"><a href="./assets/wireless/phone-wifi.jpg"><img src="./assets/wireless/phone-wifi.jpg" alt="The WiFi panel scanning the 2.4 GHz band (names covered)" width="380px"></a></p>

| Band | Channels |
|---|---|
| 2.4 GHz | 1-13 |
| 5 GHz | 36-64, 100-140 and 149-165 |

5 GHz needs an [antenna made for it](./antennas.md#wi-fi-and-bluetooth) and the amplifier on. Signals there reach
less far, and walls weaken them more.

---

## What You See

**Channel use** shows the share of time in which each channel carries a signal.
It counts everything on the channel, also signals that are not Wi-Fi, such as
Bluetooth or a microwave oven. Tap a bar to stay on that channel.

**Networks** lists each network with its channel, its security and its signal
over the noise. Networks announce themselves about ten times a second, so they
appear quickly. A network that hides its name is
listed as **(hidden)**.

**Details** has four pages:

| Page | Contents |
|---|---|
| **Networks** | All networks. Tap one for its address, signal and beacons. |
| **Devices** | Devices that send data, with the network they use, and devices that are looking for networks. |
| **Channels** | Channel use, a table with the noise and the packets of each channel, the packets of the last moments on a time line, the generations of Wi-Fi in use, and the reception settings. |
| **Packets** | The latest packets with their kind, speed and length. |

A change of band starts with empty lists. **Clear** in **Details** empties them at
any other time.

---

## Settings

These are under **Details**, **Channels**:

<p align="center"><a href="./assets/wireless/phone-wifi-channels.jpg"><img src="./assets/wireless/phone-wifi-channels.jpg" alt="The Channels page: channel use, packets, reception and settings" width="380px"></a></p>

- **Threshold**: how far a signal must rise above the noise to be examined. The
  default is 8 dB at 2.4 GHz and 5 dB at 5 GHz. A lower value finds weaker
  networks but needs more computing.
- **Time per channel while scanning**: 200 to 2000 ms. Longer finds more on each
  channel, but a round through the band takes longer.

---

## Limits

- The contents of data packets are encrypted, and are not decoded.
- Newer packets (802.11n, ac and ax) are recognised and counted, but their
  contents are not read. A device that only sends such packets is missing from
  **Devices**. Networks still show, because they announce themselves in the
  older format.
- Many phones use a random address while they search and change it regularly, so
  one phone can appear several times.
- The 6 GHz band and 2.4 GHz channel 14 are not covered.
- On a very busy channel the phone may read packet headers only, until it has
  caught up. A line in the panel says so.

---

## If Nothing Appears

| What you see | What to try |
|---|---|
| "Needs the HackRF" | Choose the HackRF in the Source tab. |
| "Needs 20 MSps" | A file was recorded at a lower rate. Record at 20 MSps. |
| No networks at 5 GHz | Switch the amp on, use a 5 GHz antenna, and lower the threshold. |
| Only very near networks | Tap **Use recommended** under **Details**, **Channels**. Both too little and too much gain hide networks. |
| "The phone fell behind" | Raise the threshold, close other apps, or let the phone cool down. |
