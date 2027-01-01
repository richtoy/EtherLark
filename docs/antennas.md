# Typical Antennas

[Manual contents](./index.md)

An antenna works best when its length fits the frequency. This page shows, for
each kind of signal, what a typical antenna looks like and how long it is. You
don't need all of them: start with the one that came with your SDR, and see
what you can hear.

The drawings are not to scale, but the sizes in them are right.

| Signal | Frequency | Rod or dipole arm | Typical antenna |
|---|---|---|---|
| [FM radio](#fm-radio) | 87.5-108 MHz | 75 cm | Telescopic rod, dipole |
| [DAB+](#dab) | 174-240 MHz | 35 cm | Upright dipole |
| [Aircraft radio](#aircraft-radio) | 118-137 MHz | 57 cm | Ground plane, discone |
| [Aircraft positions (ADS-B)](#aircraft-positions) | 1090 MHz | 6.6 cm | Small ground plane, collinear |
| [Ships (AIS)](#ships) | 162 MHz | 44 cm | Ground plane, marine antenna |
| [Weather balloons](#weather-balloons) | 400-406 MHz | 18 cm | Whip on a magnetic foot, ground plane |
| [Pagers (P2000)](#pagers) | 169.65 MHz | 42 cm | Whip on a magnetic foot |
| [Remotes, weather and tyre sensors](#remotes-sensors-and-smart-home) | 433 MHz | 17 cm | Whip on a magnetic foot |
| [Smart home, some sensors](#remotes-sensors-and-smart-home) | 868 MHz | 8.3 cm | Whip on a magnetic foot |
| [Wi-Fi, Bluetooth, Logitech](#wi-fi-and-bluetooth) | 2.4 GHz | 3 cm | Router antenna |
| [Wi-Fi](#wi-fi-and-bluetooth) | 5 GHz | 1.3 cm | Router antenna for 5 GHz |
| [Shortwave, slow signals](#shortwave-and-slow-signals) | below 30 MHz | | Long wire, active loop |
| [Cable TV](#cable-tv) | on the cable | | None, a cable |

---

## How Long Should It Be?

A simple rod is a quarter of a wavelength long. To find its length in
centimetres, **divide 7200 by the frequency in MHz**. For 433 MHz that is
7200 / 433, or about 17 cm. A dipole has two arms of this length.

The length needn't be exact for receiving. Ten percent too long or too short
makes little difference.

Three things often matter more than the antenna itself:

- **Place**: high, at a window or outdoors, and away from computers, screens and
  their cables.
- **Direction**: hold the rod the way the transmitter does. Nearly everything on
  this page is sent upright, so stand the antenna upright.
- **The other half**: a single rod needs metal under it, such as a steel plate.
  A dipole or a ground plane brings its own.

A rod also works at about three times its frequency. That is why an antenna for
144 MHz is often sold for 433 MHz too.

---

## FM Radio

[![FM radio: 87.5-108 MHz. Strong signals, so almost any rod works: Telescopic rod: Comes with many SDRs. Pull it out to about 75 cm. Dipole: Two equal arms, cable between. For weak stations: broad side towards the transmitter.](assets/how/ant-fm.png)](assets/how/ant-fm.png)

<p align="center">
  <a href="assets/antennas/fm-dab-roof.jpg"><img src="assets/antennas/fm-dab-roof.jpg" alt="A ring antenna for FM and an upright dipole for DAB on a chimney" width="45%"></a>
</p>

*On a roof: the ring at the top is for FM, the upright dipole below it for DAB.*

For [FM stations](./fm-stations.md). Local stations are strong, so a rod indoors
is usually enough. Transmitters send upright, flat or both, so try the dipole
both ways. If stations appear in several places, the signal is too strong:
lower the gain or shorten the rod.

---

<a id="dab"></a>

## DAB+ Digital Radio

[![DAB+ digital radio: 174-240 MHz. Always upright: Upright dipole: Two arms, one up, one down. Lead the cable away sideways. At a window, away from screens. Telescopic rod: Set it to about 35 cm, upright. Enough close to a transmitter.](assets/how/ant-dab.png)](assets/how/ant-dab.png)

The upright dipole on the chimney [above](#fm-radio) is for DAB.

For [DAB+](./dab.md), which is sent upright. Moving the antenna by as little as
15 cm can decide between silence and clear sound, because the signal arrives by
several paths. Small DAB window antennas with an SMA plug work too. Most have an
amplifier that needs power through the cable.

---

## Aircraft Radio

[![Aircraft radio (voice): 118-137 MHz, AM. Upright, and high up: Ground plane: One rod up, four sloping down. Simple to make, good outdoors. Discone: Covers a wide range, such as 100-1000 MHz. The usual choice for scanners: one for all.](assets/how/ant-air.png)](assets/how/ant-air.png)

<p align="center">
  <a href="assets/antennas/ground-plane.jpg"><img src="assets/antennas/ground-plane.jpg" alt="A ground plane antenna with three sloping rods" width="37%"></a>
  <a href="assets/antennas/discone.jpg"><img src="assets/antennas/discone.jpg" alt="A discone antenna on a mast" width="59%"></a>
</p>

*Left: a ground plane, here with three sloping rods. Right: a discone, above a weather station.*

For voice in [AM](./demodulation.md), also with the
[airband list](./windows-modes.md#airband-list) of the Windows app. Height helps
most: an aircraft is heard from far away, but a control tower only from nearby.
A telescopic rod of 57 cm is fine to begin with. Military aircraft use
225-400 MHz, where a rod of about 23 cm fits.

---

<a id="aircraft-positions"></a>

## Aircraft Positions (ADS-B)

[![Aircraft positions (ADS-B): 1090 MHz. It must see the sky: Small ground plane: Five short pieces of wire on a socket. Cut them to within a few millimetres. Collinear: Several antennas on top of each other in one tube. Hears further near the horizon. For a mast.](assets/how/ant-adsb.png)](assets/how/ant-adsb.png)

<p align="center">
  <a href="assets/antennas/adsb-dipole.jpg"><img src="assets/antennas/adsb-dipole.jpg" alt="A homemade dipole for 1090 MHz next to a ruler" width="79%"></a>
  <a href="assets/antennas/collinear.jpg"><img src="assets/antennas/collinear.jpg" alt="A white collinear antenna on a mast" width="15.5%"></a>
</p>

*Left: a homemade dipole for 1090 MHz, about 14 cm long in all. Right: a collinear antenna. This one is for amateur radio; those for ADS-B look the same but are shorter.*

For [aircraft on a map](./windows-modes.md#aircraft). These signals travel in a
straight line, and walls and roofs weaken them, so put the antenna at a window
or outdoors. Use a short cable: at 1090 MHz, 10 m of thin cable loses most of
the signal. An amplifier with a filter for 1090 MHz, close to the antenna,
makes up for a long one.

---

<a id="ships"></a>

## Ships (AIS)

[![Ships (AIS and marine radio): 156-162 MHz. Upright, with a view of the water: Ground plane: Good at home near the coast or a river, as high as possible. Marine antenna: A white rod as on boats. Made for 156-162 MHz and for the weather.](assets/how/ant-ais.png)](assets/how/ant-ais.png)

For [ships on a map](./windows-modes.md#ships). Height and a free view of the
water decide how far you hear: from a hill or a dune much further than from the
beach. A telescopic rod of 44 cm is enough to try it near a harbour.

---

## Weather Balloons

For [weather balloons on a map](./windows-modes.md#weather-balloons), at
400-406 MHz. They send with very little power, but from up to 35 km high, so a
clear view of the sky matters most. Put the antenna outdoors if you can, and
away from computer screens: some fill 403-405 MHz with interference.
Both kinds of antenna under
[Remotes, Sensors and Smart Home](#remotes-sensors-and-smart-home) fit, with
rods of 18 cm; one made for 433 MHz is close enough.

---

## Pagers

[![Pagers: P2000 at 169.65 MHz; others at 137-174 or 430-470 MHz: Whip on a magnetic foot: Put it on steel, such as a radiator or a cake tin: the metal is its other half. Ground plane: Needs no metal under it. For a loft or outdoors.](assets/how/ant-pager.png)](assets/how/ant-pager.png)

For [pagers](./windows-modes.md#pagers), such as the Dutch P2000 network at
169.65 MHz. The transmitters are strong and high, so the antenna can usually
stay indoors. The ground plane looks like the one in the photo under
[Aircraft Radio](#aircraft-radio). For pagers at 430-470 MHz, take a rod of 16 cm.

---

## Remotes, Sensors and Smart Home

[![Remotes, sensors, smart home: 433 and 868 MHz. One antenna for each band: Quarter-wave whips: Half the length, twice the frequency. Upright, on steel. Short coiled antenna: Comes with many modules. Handy, but weaker. Check that it is made for your band.](assets/how/ant-ism.png)](assets/how/ant-ism.png)

<p align="center">
  <a href="assets/antennas/ground-plane-wire.jpg"><img src="assets/antennas/ground-plane-wire.jpg" alt="A ground plane antenna made of installation wire" width="39%"></a>
  <a href="assets/antennas/coil.jpg"><img src="assets/antennas/coil.jpg" alt="A coiled antenna with its plastic cover taken off" width="56%"></a>
</p>

*Left: a ground plane for 430-440 MHz, made of ordinary installation wire. Right: a coiled antenna with its cover taken off.*

For [remotes, weather and tyre sensors, Tado and Z-Wave](./windows-modes.md#remotes-sensors-and-smart-home-together).
These transmitters are weak but close, so a small antenna in the same house will
do. An antenna for 433 MHz is usually poor at 868 MHz, and the other way round.
Tyre sensors and remotes at 315 MHz, as in North America, need 23 cm.

---

## Wi-Fi and Bluetooth

[![Wi-Fi and Bluetooth: 2.4 and 5 GHz. Short rods, mind the plug: Router antenna: The working part is a short dipole inside. For 5 GHz, take one marked 5 GHz or dual band. Look into the plug: Router antennas often have an RP-SMA plug: it fits on an SDR, but there is no pin inside.](assets/how/ant-wireless.png)](assets/how/ant-wireless.png)

<p align="center">
  <a href="assets/antennas/router.jpg"><img src="assets/antennas/router.jpg" alt="A router with two antennas" width="41%"></a>
  <a href="assets/antennas/rp-sma-and-sma.jpg"><img src="assets/antennas/rp-sma-and-sma.jpg" alt="An RP-SMA plug with a hole and an SMA plug with a pin" width="54%"></a>
</p>

*Left: a router with two antennas. Right: an RP-SMA plug with a hole in the middle, and next to it the SMA plug with a pin that an SDR needs.*

For [Wi-Fi](./wifi.md), [Bluetooth and Logitech](./bluetooth.md). An antenna for
2.4 GHz is weak at 5 GHz, unless it is a dual band one.

**Check the plug.** Most router antennas have an RP-SMA plug, which looks
like the SMA plug that SDRs need and screws on just as well. Its middle is a hole
instead of a pin, so nothing touches and you hear almost nothing. Buy an antenna
with "SMA male", or an adapter from RP-SMA to SMA.

---

## Shortwave and Slow Signals

[![Shortwave and very slow signals: Below 30 MHz: SSB, Morse, FT8, time signals: Long wire: Cheap and good: outdoors, high, and away from the house with its noisy power supplies. Active loop: For a balcony or indoors. Turn it until the noise is weakest. Its amplifier needs power.](assets/how/ant-hf.png)](assets/how/ant-hf.png)

<p align="center">
  <a href="assets/antennas/long-wire.jpg"><img src="assets/antennas/long-wire.jpg" alt="A long wire, rolled up, with its transformer and insulators" width="54%"></a>
  <a href="assets/antennas/loop.jpg"><img src="assets/antennas/loop.jpg" alt="A large loop antenna wound with many turns of wire" width="41%"></a>
</p>

*Left: a long wire, rolled up, with insulators and its transformer in the grey tube. Right: a homemade loop of 2.7 m for long and medium wave; loops for shortwave are much smaller.*

For [SSB and Morse](./demodulation.md) below 30 MHz, and for
[slow signals](./windows-modes.md#slow-signals) on shortwave and below. Here the
length of a quarter wave would be many metres, and the noise from equipment in
the house matters more than the size of the antenna. Not every SDR receives
these frequencies: see the description of yours.

No room for a wire? Use somebody else's antenna: a
[web receiver](./sdr-source.md#kiwisdr-specific-settings) needs only an internet connection.

---

## Cable TV

[![Cable TV: No antenna: the signal comes through the cable: Cable from the TV socket: An IEC or F plug on the wall side, SMA on the HackRF side. Adapters are cheap. Attenuator, if needed: Against overload, which shows as extra signals or a raised noise floor. Try less gain first](assets/how/ant-cable.png)](assets/how/ant-cable.png)

<p align="center">
  <a href="assets/antennas/tv-socket.jpg"><img src="assets/antennas/tv-socket.jpg" alt="A TV wall socket without its front plate" width="50%"></a>
</p>

*A TV wall socket without its front plate: one connector is for TV, the other for radio.*

For [cable TV](./windows-modes.md#cable-tv) the SDR is connected to the TV socket
instead of an antenna. A cable carries many strong channels at once, so start
with a low gain.

---

## Other Signals

| Signal | Frequency | Rod |
|---|---|---|
| Amateur radio, 2 m band, and APRS packets | 144-148 MHz | 49 cm |
| Trams and buses (R09) | 150-170 MHz | 45 cm |
| Amateur radio, 70 cm band | 430-440 MHz | 17 cm |
| LoRa in Europe | 868 MHz | 8.3 cm |
| LoRa in North America | 915 MHz | 7.9 cm |

Not all of these have a decoder in this fork. You can see them in the
[waterfall](./fft.md) and listen to the voice channels.

For the [spectrum analyser](./windows-modes.md#spectrum-analyser), which looks at
everything, use a discone as shown under [Aircraft Radio](#aircraft-radio). For
[test signals](./windows-modes.md#test-signals) from a transmitter on the same
desk, any short rod will do.

---

## Before You Connect It

- **Power on the antenna socket** ([antenna port power](./sdr-source.md#antenna-port-power))
  is only for amplifiers that need it. Many simple antennas are a short circuit
  for it, so keep it off otherwise.
- **Never connect an SDR to an antenna that somebody transmits with**, and keep
  it away from strong transmitters. Too much signal destroys the input.
- **Outdoors**, a mast needs earthing and lightning protection. Disconnect the
  antenna in a thunderstorm, and stay far away from power lines.

---

## Photo Credits

The photos come from Wikimedia Commons. They were made smaller, and some were
cropped. Each keeps its own licence, also where it is used here.

| Photo | Photographer | Licence |
|---|---|---|
| [FM and DAB antennas](https://commons.wikimedia.org/wiki/File:FM_and_DAB_radio_antennas_in_Great_Gransden,_Cambridgeshire.jpg) | Andrew Fogg | [CC BY 2.0](https://creativecommons.org/licenses/by/2.0/) |
| [Ground plane](https://commons.wikimedia.org/wiki/File:Antenne_gp_vhf_3.jpg) | F1jmm | [CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/) |
| [Discone](https://commons.wikimedia.org/wiki/File:Discone_antenna_and_weather_station.jpg) | mr_t_77 | [CC BY-SA 2.0](https://creativecommons.org/licenses/by-sa/2.0/) |
| [Dipole for 1090 MHz](https://commons.wikimedia.org/wiki/File:Homemade_1090_MHz_ADS-B_dipole_antenna.jpg) | Happy-marmotte | [CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/) |
| [Collinear antenna](https://commons.wikimedia.org/wiki/File:Example_of_a_collinear_antenna.jpg) | Al9X3 | [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) |
| [Ground plane of wire](https://commons.wikimedia.org/wiki/File:GP-70cm.jpg) | D. Derigs | public domain |
| [Coiled antenna](https://commons.wikimedia.org/wiki/File:UHF_CB_with_rubber_ducky_exposed.jpg) | Shootthedevgru | [CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/) |
| [Router](https://commons.wikimedia.org/wiki/File:TP-Link_WR841ND_WiFi_router_transparent.png) | Florian838 | [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/) |
| [RP-SMA and SMA plugs](https://commons.wikimedia.org/wiki/File:Sma_and_rp-sma.jpg) | Fckw kyle | public domain |
| [Long wire](https://commons.wikimedia.org/wiki/File:Long-wire-and-balun-0a.jpg) | Adamantios | [CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/) |
| [Loop](https://commons.wikimedia.org/wiki/File:MF_Loop_antenna.jpg) | Chrumps | [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) |
| [TV socket](https://commons.wikimedia.org/wiki/File:Televes_antenna_socket.jpg) | Santeri Viinamäki | [CC BY-SA 4.0](https://creativecommons.org/licenses/by-sa/4.0/) |
