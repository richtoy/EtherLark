#!/usr/bin/env python3
"""Draws the antennas of docs/antennas.md: for each kind of signal two typical ones side by side.

    python3 tools/diagrams/antennas.py        (writes tools/diagrams/svg/ant-*.svg)

Then render.js, shrink.py and check.py --fix, as described in diagrams.py. The lengths come from
`quarter()`, so the drawings and the page use the same rule. The drawings are not to scale.
"""
from diagrams import (BG, CARD, CYAN, GREEN, GREY, LINE, ORANGE, PINK, PLOT, SOFT, TEXT, W, YELLOW,
                      document, head, line, rect, text)

METAL, DARK, EDGE = "#d5deea", "#26354c", "#8fa3c0"
CW, CH, TOP = 300, 380, 94              # a card, and where the cards begin
PIC = 262                               # height of the picture inside a card


def quarter(mhz):
    """A quarter of the wavelength in cm, 4 % shorter because a rod is not infinitely thin."""
    return 7200 / mhz


def cm(v):
    return f"{v:.0f} cm" if v >= 10 else f"{v:.1f} cm"


# ---------------------------------------------------------------- parts (x, y: in the card)

def rod(x1, y1, x2, y2, w=5.0, color=METAL):
    return f'<line x1="{x1:g}" y1="{y1:g}" x2="{x2:g}" y2="{y2:g}" stroke="{color}" stroke-width="{w:g}" stroke-linecap="round"/>'


def curve(d, color=GREY, w=5.0):
    return f'<path d="{d}" fill="none" stroke="{color}" stroke-width="{w:g}" stroke-linecap="round" stroke-linejoin="round"/>'


def dot(x, y, r, color):
    return f'<circle cx="{x:g}" cy="{y:g}" r="{r:g}" fill="{color}"/>'


def telescopic(x, y1, y2):
    """A telescopic rod, standing: thin at the top."""
    n, h = 4, (y2 - y1) / 4
    return [rod(x, y1 + i * h, x, y1 + (i + 1) * h, 3 + 1.8 * i) for i in range(n)] + [dot(x, y1, 4.5, METAL)]


def size(x, y1, y2, label, side=1):
    """A dimension line beside something upright."""
    return [line(x, y1, x, y2, YELLOW, 2), line(x - 6, y1, x + 6, y1, YELLOW, 2), line(x - 6, y2, x + 6, y2, YELLOW, 2),
            text(x + 10 * side, (y1 + y2) / 2 + 6, label, 18, YELLOW, 700, "start" if side > 0 else "end")]


def size_flat(y, x1, x2, label):
    return [line(x1, y, x2, y, YELLOW, 2), line(x1, y - 6, x1, y + 6, YELLOW, 2), line(x2, y - 6, x2, y + 6, YELLOW, 2),
            text((x1 + x2) / 2, y - 10, label, 18, YELLOW, 700, "middle")]


def sdr(x, y, label="SDR"):
    """The receiver, with its antenna socket on top at (x, y)."""
    return [rect(x - 6, y, 12, 14, ORANGE, 2), rect(x - 38, y + 14, 76, 34, DARK, 6, EDGE, 2),
            text(x, y + 37, label, 16, TEXT, 700, "middle")]


def magnet_foot(x, y):
    return [rect(x - 7, y - 12, 14, 12, EDGE, 2), rect(x - 30, y, 60, 15, DARK, 5, EDGE, 2),
            curve(f"M{x + 30} {y + 9}c26 0 22 14 48 14")]


def label(x, y, s, color=SOFT, anchor="middle", size=16):
    return text(x, y, s, size, color, 400, anchor)


def picture(name, title, sub, cards):
    """Two cards of (drawing, name, up to three lines)."""
    body, desc = head(title, sub), []
    for i, (parts, t, lines) in enumerate(cards):
        assert len(lines) <= 3 and max(map(len, lines)) <= 33 and len(t) <= 27, (name, t, [len(s) for s in lines])
        x = 14 + i * (CW + 12)
        body += [rect(x, TOP, CW, CH, CARD, 14, LINE), rect(x + 10, TOP + 10, CW - 20, PIC, PLOT, 8),
                 f'<g transform="translate({x} {TOP + 10})">', *parts, "</g>",
                 text(x + 16, TOP + PIC + 40, t, 20, TEXT, 700)]
        body += [text(x + 16, TOP + PIC + 64 + k * 21, s, 16.5, SOFT) for k, s in enumerate(lines)]
        desc.append(f"{t}: {' '.join(lines)}")
    document(name, W, TOP + CH + 14, f"{title}: {sub}", " ".join(desc), body)


# ---------------------------------------------------------------- whole antennas

def dipole_upright(arm, x=130):
    return [rod(x, 22, x, 116, 6), rod(x, 134, x, 228, 6), rect(x - 11, 113, 22, 24, DARK, 4, EDGE, 2),
            curve(f"M{x - 11} 125H44V252"), *size(x + 32, 22, 116, arm), *size(x + 32, 134, 228, arm)]


def ground_plane(top, legs, x=150):
    """An upright quarter wave over four sloping rods."""
    return [rod(x, 24, x, 134, 5), *[rod(x, 142, x + dx, 142 + dy, 4, EDGE) for dx, dy in ((-82, 78), (82, 78), (-34, 92), (34, 92))],
            rect(x - 9, 132, 18, 18, ORANGE, 3), curve(f"M{x} 152V254"), *size(x + 22, 24, 134, top),
            text(x + 88, 176, legs, 18, YELLOW, 700, "middle"), label(28, 170, "4 rods", anchor="start")]


def whip_on_sdr(length, x=130):
    return [*telescopic(x, 24, 194), *sdr(x, 196), *size(x + 28, 24, 194, length)]


def whip_on_magnet(length, x=110):
    """A thin whip with a magnetic foot on a steel plate."""
    return [rod(x, 30, x, 190, 3.5), *magnet_foot(x, 202), rect(26, 218, 248, 9, EDGE, 2), label(150, 246, "steel plate"),
            *size(x + 28, 30, 190, length)]


def sleeve(x, y1, y2, w=20):
    """The plastic rod of a router antenna."""
    return [rect(x - w / 2, y1, w, y2 - y1, DARK, 8, EDGE, 2), rect(x - 8, y2, 16, 14, ORANGE, 2)]


# ---------------------------------------------------------------- the pictures

def fm():
    a = cm(quarter(96))
    dip = [rod(30, 92, 138, 92, 6), rod(162, 92, 270, 92, 6), rect(138, 80, 24, 24, DARK, 4, EDGE, 2), curve("M150 104V252"),
           *size_flat(62, 30, 138, a), *size_flat(62, 162, 270, a), label(162, 180, "cable to the SDR", anchor="start")]
    picture("ant-fm", "FM radio", "87.5-108 MHz. Strong signals, so almost any rod works",
            [(whip_on_sdr(a), "Telescopic rod", ["Comes with many SDRs.", f"Pull it out to about {a}."]),
             (dip, "Dipole", ["Two equal arms, cable between.", "For weak stations: broad side", "towards the transmitter."])])


def dab():
    a = cm(quarter(207))
    picture("ant-dab", "DAB+ digital radio", "174-240 MHz. Always upright",
            [(dipole_upright(a), "Upright dipole", ["Two arms, one up, one down.", "Lead the cable away sideways.", "At a window, away from screens."]),
             (whip_on_sdr(a), "Telescopic rod", [f"Set it to about {a}, upright.", "Enough close to a transmitter."])])


def air():
    a = cm(quarter(127))
    x = 150
    cone = [rod(x - 62, 40, x + 62, 40, 5), rod(x, 40, x, 60, 4), rect(x - 8, 56, 16, 14, ORANGE, 2),
            *[rod(x, 70, x + dx, 196, 4, EDGE) for dx in (-98, -58, -20, 20, 58, 98)], curve(f"M{x} 76V254", DARK, 8),
            curve(f"M{x} 196V254", GREY, 5), label(x + 72, 45, "disc", anchor="start"), label(x + 86, 130, "cone", anchor="start")]
    picture("ant-air", "Aircraft radio (voice)", "118-137 MHz, AM. Upright, and high up",
            [(ground_plane(a, a), "Ground plane", ["One rod up, four sloping down.", "Simple to make, good outdoors."]),
             (cone, "Discone", ["Covers a wide range, such as", "100-1000 MHz. The usual choice", "for scanners: one for all."])])


def tube(length):
    """A collinear antenna: several short ones in one tube."""
    x = 120
    return [rect(x - 11, 20, 22, 190, METAL, 9), rect(x - 15, 204, 30, 24, DARK, 3, EDGE, 2), curve(f"M{x} 228V254"),
           rod(x + 1, 30, x + 1, 200, 2, ORANGE), *[rect(x - 4, y, 10, 14, ORANGE, 2) for y in (50, 88, 126, 164)],
           *size(x + 36, 20, 210, length)]


def adsb():
    a = cm(quarter(1090))
    picture("ant-adsb", "Aircraft positions (ADS-B)", "1090 MHz. It must see the sky",
            [(ground_plane(a, a), "Small ground plane", ["Five short pieces of wire on a", "socket. Cut them to within a few", "millimetres."]),
             (tube("30-100 cm"), "Collinear", ["Several antennas on top of each", "other in one tube. Hears further", "near the horizon. For a mast."])])


def ships():
    a = cm(quarter(162))
    picture("ant-ais", "Ships (AIS and marine radio)", "156-162 MHz. Upright, with a view of the water",
            [(ground_plane(a, a), "Ground plane", ["Good at home near the coast", "or a river, as high as possible."]),
             (tube("1-2.5 m"), "Marine antenna", ["A white rod as on boats.", "Made for 156-162 MHz and for", "the weather."])])


def vhf():
    a = cm(quarter(169.65))
    x = 150
    picture("ant-pager", "Pagers", "P2000 at 169.65 MHz; others at 137-174 or 430-470 MHz",
            [(whip_on_magnet(a), "Whip on a magnetic foot", ["Put it on steel, such as a", "radiator or a cake tin:", "the metal is its other half."]),
             (ground_plane(a, a, x), "Ground plane", ["Needs no metal under it.", "For a loft or outdoors."])])


def ism():
    a, b = cm(quarter(433.9)), cm(quarter(868.3))
    steel = [rect(20, 218, 260, 9, EDGE, 2), label(150, 246, "steel plate")]
    two = [rod(66, 36, 66, 190, 3.5), rect(59, 190, 14, 12, EDGE, 2), rect(38, 202, 56, 15, DARK, 5, EDGE, 2),
           *size(88, 36, 190, a), rod(190, 112, 190, 190, 3.5), rect(183, 190, 14, 12, EDGE, 2),
           rect(162, 202, 56, 15, DARK, 5, EDGE, 2), *size(210, 112, 190, b),
           label(66, 27, "433 MHz", TEXT), label(190, 98, "868 MHz", TEXT), *steel]
    x = 110
    zig = "M110 188" + "".join(f"l{dx} -7" for dx in (12, -24, 24, -24, 24, -24, 24, -24)) + "l12 -7"
    coil = [curve(zig, METAL, 3.5), rod(x, 125, x, 70, 3.5), rect(x - 7, 190, 14, 12, EDGE, 2), rect(x - 28, 202, 56, 15, DARK, 5, EDGE, 2),
            *size(x + 34, 70, 190, "5-12 cm"), label(x + 44, 165, "coil inside", anchor="start"), *steel]
    picture("ant-ism", "Remotes, sensors, smart home", "433 and 868 MHz. One antenna for each band",
            [(two, "Quarter-wave whips", ["Half the length, twice the", "frequency. Upright, on steel."]),
             (coil, "Short coiled antenna", ["Comes with many modules. Handy,", "but weaker. Check that it is", "made for your band."])])


def wireless():
    x = 84
    a, b = cm(2 * quarter(2440)), cm(2 * quarter(5500))
    inside = [*sleeve(x, 30, 212, 28), rod(x, 50, x, 104, 4, ORANGE), rect(x - 7, 108, 14, 54, "none", 2, ORANGE, 3),
              curve(f"M{x} 104V212", GREY, 3), *size(x + 32, 50, 162, a), label(x + 42, 134, "at 2.4 GHz", anchor="start"),
              label(x + 42, 156, f"({b} at 5)", anchor="start")]

    def plug(cx, title, antenna_pin, socket_pin):
        s = [label(cx, 40, title, TEXT), rect(cx - 27, 62, 54, 46, EDGE, 6), dot(cx, 85, 16, PLOT),
             rect(cx - 22, 164, 44, 46, ORANGE, 4), dot(cx, 187, 15, PLOT)]
        s += [dot(cx, 85, 5, YELLOW)] if antenna_pin else [dot(cx, 85, 6, LINE)]
        s += [dot(cx, 187, 5, YELLOW)] if socket_pin else [dot(cx, 187, 6, LINE)]
        return s

    plugs = [*plug(82, "SMA", True, False), *plug(218, "RP-SMA", False, False),
             label(150, 90, "antenna"), label(150, 192, "SDR"),
             label(82, 138, "contact", GREEN), label(218, 138, "no contact", PINK),
             label(82, 238, "pin in hole", GREEN), label(218, 238, "no pin at all", PINK)]
    picture("ant-wireless", "Wi-Fi and Bluetooth", "2.4 and 5 GHz. Short rods, mind the plug",
            [(inside, "Router antenna", ["The working part is a short", "dipole inside. For 5 GHz, take", "one marked 5 GHz or dual band."]),
             (plugs, "Look into the plug", ["Router antennas often have an", "RP-SMA plug: it fits on an SDR,", "but there is no pin inside."])])


def shortwave():
    wire = [rod(20, 250, 280, 250, 2, LINE), rod(268, 250, 268, 40, 6, EDGE), rect(20, 120, 50, 130, DARK, 3, EDGE, 2),
            '<polygon points="12,122 45,92 78,122" fill="#26354c" stroke="#8fa3c0" stroke-width="2"/>',
            rod(70, 138, 266, 44, 2.5, ORANGE), rect(62, 134, 14, 16, YELLOW, 2), curve("M68 150V190H52", GREY, 3),
            f'<g transform="translate(166 78) rotate(-25.6)">{text(0, 0, "10-20 m of wire", 17, YELLOW, 700, "middle")}</g>',
            label(84, 172, "transformer 9:1", anchor="start"), label(84, 192, "(unun)", anchor="start")]
    x = 150
    loop = [f'<circle cx="{x}" cy="104" r="76" fill="none" stroke="{METAL}" stroke-width="6"/>',
            rect(x - 18, 168, 36, 26, DARK, 4, EDGE, 2), curve(f"M{x} 194V254"), label(x + 26, 208, "amplifier", anchor="start"),
            *size_flat(112, x - 72, x + 72, "60-100 cm")]
    picture("ant-hf", "Shortwave and very slow signals", "Below 30 MHz: SSB, Morse, FT8, time signals",
            [(wire, "Long wire", ["Cheap and good: outdoors, high,", "and away from the house with", "its noisy power supplies."]),
             (loop, "Active loop", ["For a balcony or indoors. Turn it", "until the noise is weakest.", "Its amplifier needs power."])])


def cable():
    box = [rect(28, 70, 92, 110, METAL, 10), dot(74, 104, 17, DARK), dot(74, 104, 5, METAL), dot(74, 150, 17, DARK),
           dot(74, 150, 9, PLOT), label(74, 60, "wall socket", TEXT), curve("M92 104H150V206H172"),
           rect(172, 198, 20, 16, ORANGE, 2), label(182, 236, "adapter"), rect(192, 188, 76, 36, DARK, 6, EDGE, 2),
           text(230, 212, "HackRF", 16, TEXT, 700, "middle"), label(160, 130, "75 ohm cable", anchor="start")]
    att = [label(150, 50, "strong signal", TEXT), curve("M24 108H92"), rect(92, 88, 104, 40, ORANGE, 6),
           text(144, 114, "10-20 dB", 18, BG, 700, "middle"), curve("M196 108H276"), label(144, 152, "attenuator"),
           *[rod(40 + i * 10, 214, 40 + i * 10, 214 - h, 6, PINK) for i, h in enumerate((26, 40, 34, 44, 30))],
           *[rod(210 + i * 10, 214, 210 + i * 10, 214 - h, 6, GREEN) for i, h in enumerate((12, 18, 15, 20, 14))],
           curve("M112 196H182", CYAN, 3), f'<polygon points="192,196 178,189 178,203" fill="{CYAN}"/>']
    picture("ant-cable", "Cable TV", "No antenna: the signal comes through the cable",
            [(box, "Cable from the TV socket", ["An IEC or F plug on the wall", "side, SMA on the HackRF side.", "Adapters are cheap."]),
             (att, "Attenuator, if needed", ["Against overload, which shows", "as extra signals or a raised", "noise floor. Try less gain first"])])


def main():
    for f in (fm, dab, air, adsb, ships, vhf, ism, wireless, shortwave, cable):
        f()


if __name__ == "__main__":
    main()
