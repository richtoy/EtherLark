# Bluetooth and Logitech

[Manual contents](./index.md)

The **Bluetooth** mode shows Bluetooth devices nearby, and Logitech mice and
keyboards. It needs a [HackRF](./decoders.md#what-you-need) with a
[2.4 GHz antenna](./antennas.md#wi-fi-and-bluetooth), and only receives.

How it works, in pictures:
[Low Energy](./how-demodulators-work.md#bluetooth-low-energy),
[connections](./how-demodulators-work.md#connections),
[classic](./how-demodulators-work.md#classic-bluetooth) and
[Logitech](./how-demodulators-work.md#logitech-unifying).

---

## Which View Do I Need?

| You want to see | View |
|---|---|
| Phones, watches, trackers and sensors that announce themselves | [Low Energy](#low-energy) |
| A Bluetooth mouse, keyboard or watch while it is in use | [Connections](#connections) |
| A Logitech mouse or keyboard with the **green Logi Bolt** logo | [Connections](#connections) |
| A Logitech mouse or keyboard with the **orange Unifying** star | [Logitech](#logitech) |
| Headphones, speakers and car kits that play music or calls | [Classic](#classic) |

Many newer Logitech devices can be switched between several computers. The same
mouse then shows up in **Connections** whether it is linked to its Bolt
receiver or directly by Bluetooth, because both use Bluetooth Low Energy.

---

## Getting Started

1. Choose the HackRF in the Source tab and press **Start**.
2. Choose **Bluetooth** in the [Demodulation tab](./demodulation.md).
3. Open **Details**, then **Reception**, and tap **Use recommended** next to the
   gains (amp on, LNA 32 dB, VGA 20 dB). This is only needed once.
4. Pick a view, and a channel or range. **Cycle** goes through all of them.

<p align="center"><a href="./assets/wireless/phone-ble.jpg"><img src="./assets/wireless/phone-ble.jpg" alt="The Bluetooth panel on channel 37, with the devices nearby (addresses covered)" width="380px"></a></p>

**Details** opens full-screen pages with the devices or connections, the latest
packets, and the reception. **Clear** there empties the lists.

### Why Are There Ranges?

Bluetooth and Logitech devices use the whole band from 2400 to 2480 MHz, and
the HackRF receives 20 MHz of it at once. Except in Low Energy, the band is
therefore split into four ranges. Bluetooth connections change channel all the
time, so each range hears about a quarter of the packets of every connection.
That is enough to find them.

---

## Low Energy

Devices announce themselves on three channels: **37**, **38** and **39**. Most
use all three in turn, so one channel already shows nearly every device.

A device is listed with its name, or its maker if it sends no name, its address
and its signal over the noise. Tap it for more: how often it sends, which
services it offers and which kinds of packets it sent.

The letter after the address tells what kind it is:

| Letter | Address |
|---|---|
| **P** | Public: fixed, given by the maker |
| **S** | Random, but stays the same |
| **R**, **N** | Private: changes every 15 minutes or so, so one phone can appear more than once |

A device that is connected often stops announcing itself. Look for it in
**Connections**.

---

## Connections

This view shows Low Energy devices **while they are in use**. The ranges are
2404-2422, 2424-2442, 2444-2462 and 2460-2478 MHz.

**To find your own mouse or keyboard**, stay on one range, then move the mouse
or press a few keys. The connection whose **data/s** rises is yours: a mouse or
keyboard only sends data while it is used.

<p align="center"><a href="./assets/wireless/phone-connections.jpg"><img src="./assets/wireless/phone-connections.jpg" alt="The Connections view: a mouse in use, a keyboard at rest and a weak third connection (addresses covered)" width="380px"></a></p>

| Value | Meaning |
|---|---|
| Address | A random number, new with every connection. It is not the address of the device. |
| data/s | Packets with contents in the last second |
| Meeting interval | How often the two sides meet: every 7.5 ms for a quick mouse, up to 4 s for a sensor |
| 1 or 2 Mbit/s | The speed of the connection |
| Signal of each side | The PC, phone or receiver, and the device. The stronger one is often the closer one. |
| Name in the title | A guess from the interval and the length of the packets |

**Hide keep-alive** on the **Packets** page leaves out empty packets that only
keep the connection up.

<p align="center"><a href="./assets/wireless/phone-connections-packets.jpg"><img src="./assets/wireless/phone-connections-packets.jpg" alt="The packets of a mouse in use, with Hide keep-alive switched on (addresses covered)" width="380px"></a></p>

---

## Classic

Headphones, speakers and car kits hop over 79 channels, 1600 times a second.
The view hears 19 channels at once and lists the connections it recognises, with
the packet types, which tell music, calls and an idle link apart.

| Title | Meaning |
|---|---|
| **Connection** | A link that carries data, such as music or a call |
| **Idle connection** | Linked, but hardly any packet carries data |
| **Calling this device** | Some device is trying to reach the one with this address |
| **Looking for devices** | A search for anything nearby |

**Question marks in an address** stand for the parts that can't be received. An
address has six bytes. A connection sends the last three directly, and the app
can usually work out a fourth from the checksums. The first two are never sent
and always stay **??**. Three pairs of question marks mean that the fourth byte
isn't known yet, which is common for idle connections. Names are not sent in the
clear either.

---

## Logitech

Logitech mice and keyboards with a **Unifying** receiver (orange star) don't
use Bluetooth, but a radio of their own at 2 Mbit/s on 24 channels between 2405
and 2474 MHz.

**Move the mouse or press a key**: at rest the devices send nothing. With
**Cycle**, the app stays on a range while a device is in use there, and moves on
30 seconds after the last key or movement.

The list shows whether it is a mouse or a keyboard, its address, channel and
signal, and how often packets are sent. A combined keyboard and touchpad shows
as "Keyboard with touchpad or mouse". Tap an entry for the signal of its
receiver, repeated packets and the packet types. Devices whose addresses start with the same four bytes belong
to the same receiver. An address that ends in **00** is the receiver's own.

**Hide keep-alive and ACK** leaves out packets that only keep the connection up
or confirm another packet. The counts in the list still include them.

**Reconnecting** can show for a moment when a device wakes up and calls its
receiver.

---

## Reception Page

| Value | Meaning |
|---|---|
| **Noise** | The background level |
| **Decoder load** | Share of a processor core in use. Connections and Logitech need the most: about 50-70 % on a Pixel 8 Pro. |
| **Blocks lost** | Should stay at 0. If it rises, the phone can't keep up and packets are missing. |
| **Time per channel while cycling** | 0.5, 1, 2 or 5 seconds |

---

## Limits

- The views show the kind, length, timing and strength of packets. They don't
  show or keep what is typed, how a mouse moves, or any sound. Most connections
  are encrypted.
- In **Low Energy**, additional data that newer devices send on other channels
  is not received.
- If two devices send at the same moment, one or both packets are lost. Near a
  busy Wi-Fi network some loss is normal.

---

## If Nothing Appears

| What you see | What to try |
|---|---|
| Nothing in Logitech | Use the device while you look. If its logo is green, choose **Connections**. |
| Nothing in Connections | Use the device. If it was idle for a while, wait a few seconds. |
| A device is missing from Low Energy | It may be connected: look in **Connections**. |
| Packets come and go with **Cycle** | Choose one range and stay on it. |
| Blocks lost rises | Close other apps and let the phone cool down. |
