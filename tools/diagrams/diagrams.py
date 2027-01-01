#!/usr/bin/env python3
"""Draws the diagrams of docs/how-it-works.md and docs/how-demodulators-work.md.

    pip install numpy
    python3 tools/diagrams/diagrams.py        (writes tools/diagrams/svg/*.svg)
    python3 tools/diagrams/waterfalls.py      (the waterfall pictures, svg/wf-*.svg)
    python3 tools/diagrams/antennas.py        (the antennas of docs/antennas.md, svg/ant-*.svg)
    node tools/diagrams/render.js             (docs/assets/how/*.png, needs Playwright)
    python3 tools/diagrams/shrink.py          (smaller PNG files, needs Pillow)
    python3 tools/diagrams/check.py --fix     (copies the descriptions into the pages' alt texts)

Every diagram is a column of steps: a small plot on the left, a few words on the right. One
column stays readable on a phone. The plots are computed from simulated signals that go through
the step they show, they are not drawn by hand. The names and numbers in them are made up.
"""
from html import escape
from pathlib import Path

import numpy as np

OUT = Path(__file__).resolve().parent / "svg"

BG, CARD, PLOT, LINE = "#0f1b2d", "#1a2b45", "#0b1524", "#33496b"
TEXT, SOFT = "#f4f7fc", "#b9c8de"
CYAN, ORANGE, GREEN, PINK, YELLOW, GREY = "#4dd0e1", "#ffb74d", "#81c784", "#f48fb1", "#fff176", "#6f86a8"
FONT = "font-family=\"Roboto,'Segoe UI',Helvetica,Arial,sans-serif\""

W = 640                    # width of a diagram
PW, PH = 236, 124          # a step's plot
RH, GAP = 152, 26          # a step's card and the arrow below it

rng = np.random.default_rng(7)


# ---------------------------------------------------------------- SVG pieces

def text(x, y, s, size=18, color=TEXT, weight=400, anchor="start"):
    return (f'<text x="{x:g}" y="{y:g}" font-size="{size}" fill="{color}" font-weight="{weight}" '
            f'text-anchor="{anchor}">{escape(s)}</text>')


def rect(x, y, w, h, fill, r=0, stroke=None, sw=1, opacity=None):
    s = f'<rect x="{x:.1f}" y="{y:.1f}" width="{w:.1f}" height="{h:.1f}" fill="{fill}"'
    s += f' rx="{r}"' if r else ""
    s += f' stroke="{stroke}" stroke-width="{sw}"' if stroke else ""
    s += f' fill-opacity="{opacity}"' if opacity is not None else ""
    return s + "/>"


def line(x1, y1, x2, y2, color=LINE, w=1.0, dash=None):
    d = f' stroke-dasharray="{dash}"' if dash else ""
    return f'<line x1="{x1:.1f}" y1="{y1:.1f}" x2="{x2:.1f}" y2="{y2:.1f}" stroke="{color}" stroke-width="{w}"{d}/>'


def dots(xs, ys, color, r=2.0, opacity=1.0):
    """Many dots as one path (a zero-length line with round ends is a dot)."""
    d = "".join(f"M{x:.1f} {y:.1f}h0" for x, y in zip(xs, ys))
    return f'<path d="{d}" stroke="{color}" stroke-width="{2 * r}" stroke-linecap="round" stroke-opacity="{opacity}"/>'


def path(xs, ys, color, w=2.0, fill=None, base=None, opacity=0.25):
    d = "M" + "L".join(f"{x:.1f} {y:.1f}" for x, y in zip(xs, ys))
    out = ""
    if fill:
        out = f'<path d="{d}L{xs[-1]:.1f} {base:.1f}L{xs[0]:.1f} {base:.1f}Z" fill="{fill}" fill-opacity="{opacity}"/>'
    return out + f'<path d="{d}" fill="none" stroke="{color}" stroke-width="{w}" stroke-linejoin="round"/>'


def arrow(x1, y1, x2, y2, color, w=2.5):
    a = np.arctan2(y2 - y1, x2 - x1)
    tip = [(x2 - 9 * np.cos(a + s), y2 - 9 * np.sin(a + s)) for s in (0.45, -0.45)]
    pts = f"{x2:.1f},{y2:.1f} " + " ".join(f"{x:.1f},{y:.1f}" for x, y in tip)
    return line(x1, y1, x2 - 5 * np.cos(a), y2 - 5 * np.sin(a), color, w) + f'<polygon points="{pts}" fill="{color}"/>'


class Plot:
    """A plot of PW x PH; collects SVG in `s`."""

    def __init__(self, w=PW, h=PH):
        self.w, self.h, self.s = w, h, [rect(0, 0, w, h, PLOT, 8)]

    def add(self, *s):
        self.s += s
        return self

    def label(self, x, y, s, color=SOFT, size=13, anchor="middle", weight=400):
        return self.add(text(x, y, s, size, color, weight, anchor))

    def wave(self, y, color=CYAN, mid=0.5, amp=0.4, w=2.0, x0=0.03, x1=0.97, fill=False):
        """`y` in -1…1 around `mid` (fraction of the height)."""
        xs = np.linspace(x0, x1, len(y)) * self.w
        ys = (mid - np.asarray(y) * amp) * self.h
        return self.add(path(xs, ys, color, w, color if fill else None, mid * self.h))

    def spectrum(self, y, color=CYAN, w=1.8, base=0.86, top=0.1, opacity=0.25):
        """`y` in 0…1 from the plot's base line up."""
        xs = np.linspace(0.03, 0.97, len(y)) * self.w
        ys = (base - np.clip(y, 0, 1) * (base - top)) * self.h
        return self.add(path(xs, ys, color, w, color, base * self.h, opacity))

    def axis(self, y=0.86, ticks=()):
        self.add(line(0.03 * self.w, y * self.h, 0.97 * self.w, y * self.h))
        for x, s in ticks:
            self.label((0.03 + 0.94 * x) * self.w, self.h - 5, s, size=12)
        return self

    def band(self, x0, x1, color=GREEN, y0=0.06, y1=0.86):
        a, b = ((0.03 + 0.94 * v) * self.w for v in (x0, x1))
        return self.add(rect(a, y0 * self.h, b - a, (y1 - y0) * self.h, color, 4, color, 1.5, 0.14))

    def plane(self, cx=None, cy=None, r=50):
        cx, cy = cx or self.w / 2, cy or self.h / 2
        self.add(line(cx - r - 6, cy, cx + r + 6, cy), line(cx, cy - r - 6, cx, cy + r + 6))
        return cx, cy, r

    def points(self, z, color=CYAN, r=2.0, cx=None, cy=None, scale=50, opacity=0.8):
        cx, cy = cx or self.w / 2, cy or self.h / 2
        return self.add(dots(cx + z.real * scale, cy - z.imag * scale, color, r, opacity))

    def cells(self, items, y, h=26, x=8, w=None, size=14):
        """A row of boxes: (text, relative width, colour)."""
        w = w or self.w - 16
        total = sum(i[1] for i in items)
        for s, rel, color in items:
            cw = w * rel / total
            self.add(rect(x + 1, y, cw - 2, h, color, 4, color, 1, 0.28))
            self.label(x + cw / 2, y + h / 2 + size * 0.36, s, TEXT, size)
            x += cw
        return self

    def svg(self, x, y):
        return f'<g transform="translate({x:g} {y:g})">' + "".join(self.s) + "</g>"


def document(name, w, h, title, desc, body):
    svg = (f'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 {w} {h}" width="{w}" height="{h}" role="img" {FONT}>'
           f"<title>{escape(title)}</title><desc>{escape(desc)}</desc>" + rect(0, 0, w, h, BG, 18) + "".join(body) + "</svg>\n")
    OUT.mkdir(parents=True, exist_ok=True)
    (OUT / f"{name}.svg").write_text(svg, encoding="utf-8")


def head(title, sub, w=W):
    return [text(24, 46, title, 29, TEXT, 700), text(24, 74, sub, 18, SOFT)]


def step(y, n, plot, title, lines, last=False, w=W):
    """One card: plot, number, title and up to three lines."""
    edge = GREEN if last else LINE
    out = [rect(14, y, w - 28, RH, CARD, 14, edge, 2 if last else 1), plot.svg(28, y + (RH - PH) / 2)]
    x = 28 + PW + 18
    out.append(f'<circle cx="{x + 14}" cy="{y + 32}" r="14" fill="{GREEN if last else CYAN}"/>')
    out.append(text(x + 14, y + 38, str(n), 17, BG, 700, "middle"))
    out.append(text(x + 36, y + 39, title, 20, TEXT, 700))
    out += [text(x, y + 70 + i * 25, s, 18, SOFT) for i, s in enumerate(lines)]
    return out


def flow(name, title, sub, steps):
    """A diagram: steps of (plot, title, lines) from top to bottom; the last is the result."""
    y = 94
    body = head(title, sub)
    for n, (plot, t, lines) in enumerate(steps, 1):
        assert len(lines) <= 3 and max(map(len, lines)) <= 39 and len(t) <= 26, (name, t, [len(s) for s in lines])
        body += step(y, n, plot, t, lines, n == len(steps))
        y += RH
        if n < len(steps):
            body.append(arrow(28 + PW / 2, y + 2, 28 + PW / 2, y + GAP - 2, CYAN, 3))
            y += GAP
    desc = " ".join(f"{i}. {t}: {' '.join(ls)}" for i, (_, t, ls) in enumerate(steps, 1))
    document(name, W, y + 16, f"{title}: {sub}", desc, body)


# ---------------------------------------------------------------- signals

def noise(n):
    return rng.normal(size=n)


def smooth(x, w):
    k = np.hanning(w + 2)[1:-1]
    return np.convolve(x, k / k.sum(), "same")


def speech(n, seed=1):
    """Something that looks like a voice, -1…1."""
    t = np.linspace(0, 1, n)
    y = np.sin(2 * np.pi * 5 * t + seed) * 0.6 + np.sin(2 * np.pi * 11 * t + 2 * seed) * 0.35 + np.sin(2 * np.pi * 2 * t) * 0.3
    return y / np.abs(y).max()


def hump(x, center, width, height, edge=6.0):
    """A band with soft edges, for spectra."""
    return height / (1 + np.exp(np.minimum((np.abs(x - center) - width / 2) * edge / width * 4, 50)))


def spec(parts, n=150, floor=0.13, seed=3):
    """A noisy spectrum: `parts` are (centre, width, height), x from 0 to 1."""
    r = np.random.default_rng(seed)
    x = np.linspace(0, 1, n)
    y = floor + sum((hump(x, *p) for p in parts), 0 * x)
    return y * (1 + 0.13 * r.normal(size=n)) + 0.012 * r.normal(size=n)


def lanes(p, rows, y0=12, h=92):
    """Horizontal lines for a time/channel picture; returns the row height."""
    for i in range(rows + 1):
        p.add(line(12, y0 + h * i / rows, p.w - 12, y0 + h * i / rows, "#22344f"))
    return h / rows


def pick(parts, lo, hi, ticks, seed=3):
    """The first step of the voice modes: the channel and its neighbours."""
    p = Plot().spectrum(spec(parts, seed=seed), GREY, opacity=0.2)
    x = np.linspace(0, 1, 150)
    y = spec(parts, seed=seed)
    keep = (x >= lo) & (x <= hi)
    xs = (0.03 + 0.94 * x[keep]) * PW
    base, top = 0.86, 0.1
    p.add(path(xs, (base - np.clip(y[keep], 0, 1) * (base - top)) * PH, CYAN, 2, CYAN, base * PH, 0.35))
    return p.band(lo, hi).axis(ticks=ticks)


def speaker(y, y2=None):
    p = Plot()
    p.add('<path d="M16 50h14l18-15v54l-18-15h-14z" fill="#81c784"/>',
          '<path d="M56 48q10 14 0 28M65 40q16 22 0 44" fill="none" stroke="#81c784" stroke-width="3.5" stroke-linecap="round"/>')
    if y2 is None:
        p.wave(y, GREEN, 0.5, 0.33, x0=0.36)
    else:
        p.wave(y, GREEN, 0.28, 0.17, x0=0.42).wave(y2, YELLOW, 0.72, 0.17, x0=0.42)
        p.label(90, 40, "L", GREEN, 15).label(90, 94, "R", YELLOW, 15)
    return p


def bits_wave(bits, sps=12, soft=5):
    return smooth(np.repeat([1.0 if b else -1.0 for b in bits], sps), soft)


def constellation(order, sigma, n, rot=0.0):
    side = int(np.sqrt(order))
    lv = np.arange(side) * 2 - side + 1
    z = (rng.choice(lv, n) + 1j * rng.choice(lv, n)) / (side - 1)
    return (z + sigma * (rng.normal(size=n) + 1j * rng.normal(size=n))) * np.exp(1j * rot)


# ---------------------------------------------------------------- the basics

def overview():
    w = 720
    b = [text(28, 50, "From the air to your screen", 32, TEXT, 700),
         text(28, 82, "A software defined radio (SDR) turns radio waves into", 19, SOFT),
         text(28, 107, "numbers. The app does everything else with them.", 19, SOFT)]

    def card(y, h, color=LINE):
        b.append(rect(16, y, w - 32, h, CARD, 16, color, 1.5))

    # antenna
    card(126, 150)
    p = Plot(270, 122)
    t = np.linspace(0, 1, 200)
    for f, c, m, a in ((3, PINK, 0.25, 0.14), (9, ORANGE, 0.42, 0.10), (22, YELLOW, 0.60, 0.09), (6, GREEN, 0.78, 0.12)):
        p.wave(np.sin(2 * np.pi * f * t + m * 9), c, m, a, 2, 0.32, 0.97)
    p.add(line(44, 112, 44, 36, TEXT, 4), line(44, 58, 18, 24, TEXT, 4), line(44, 58, 70, 24, TEXT, 4), line(44, 36, 44, 20, TEXT, 4))
    b.append(p.svg(30, 140))
    b += [text(322, 172, "The antenna", 23, TEXT, 700), text(322, 202, "hears everything at once: radio", 19, SOFT),
          text(322, 228, "stations, phones, Wi-Fi, remote", 19, SOFT), text(322, 254, "controls, aircraft …", 19, SOFT)]
    b.append(arrow(360, 279, 360, 303, CYAN, 3.5))
    # SDR
    card(306, 178)
    p = Plot(270, 150)
    for i, (s, c) in enumerate((("Amplify", PINK), ("Tune: pick a slice", ORANGE), ("Measure (ADC)", GREEN))):
        p.add(rect(22, 9 + i * 48, 226, 36, c, 8, c, 1.5, 0.22)).label(135, 33 + i * 48, s, TEXT, 17)
        if i:
            p.add(arrow(135, -3 + i * 48, 135, 9 + i * 48, SOFT, 2))
    b.append(p.svg(30, 320))
    b += [text(322, 354, "The SDR, a small USB radio", 23, TEXT, 700), text(322, 386, "makes the signals stronger, picks a", 19, SOFT),
          text(322, 412, "slice of the spectrum and measures", 19, SOFT), text(322, 438, "it up to twenty million times", 19, SOFT),
          text(322, 464, "a second.", 19, SOFT)]
    b.append(arrow(360, 487, 360, 511, CYAN, 3.5))
    # IQ
    card(514, 170, CYAN)
    p = Plot(270, 138)
    n = np.linspace(0, 1, 160)
    ph = 2 * np.pi * (3 * n + 0.35 * np.sin(2 * np.pi * n))
    a = 0.75 + 0.25 * np.sin(2 * np.pi * 2 * n)
    p.wave(a * np.cos(ph), CYAN, 0.27, 0.19, 2.2, 0.14).wave(a * np.sin(ph), ORANGE, 0.72, 0.19, 2.2, 0.14)
    k = np.arange(4, 160, 8)
    xs = (0.14 + 0.83 * k / 159) * 270
    p.add(dots(xs, (0.27 - 0.19 * (a * np.cos(ph))[k]) * 138, TEXT, 2.3), dots(xs, (0.72 - 0.19 * (a * np.sin(ph))[k]) * 138, TEXT, 2.3))
    p.label(18, 43, "I", CYAN, 20, weight=700).label(18, 106, "Q", ORANGE, 20, weight=700)
    b.append(p.svg(30, 530))
    b += [text(322, 554, "The output: I/Q data", 23, TEXT, 700), text(322, 584, "Two numbers for each moment,", 19, SOFT),
          text(322, 610, "called I and Q. This stream still", 19, SOFT), text(322, 636, "holds every signal in the slice,", 19, SOFT),
          text(322, 662, "mixed together.", 19, SOFT)]
    b.append(arrow(360, 687, 360, 711, CYAN, 3.5))
    # software
    card(714, 610, GREEN)
    b += [text(w / 2, 751, "The app pulls them apart, all in software", 24, TEXT, 700, "middle")]
    cw, ch = 326, 170
    x = np.linspace(0, 1, 150)

    def tile(i, plot, title, sub):
        tx, ty = 26 + (i % 2) * (cw + 16), 768 + (i // 2) * (ch + 12)
        b.append(rect(tx, ty, cw, ch, BG, 12))
        b.append(plot.svg(tx + 12, ty + 12))
        b.append(text(tx + 14, ty + 126, title, 20, TEXT, 700))
        b.append(text(tx + 14, ty + 152, sub, 17, SOFT))

    def small():
        return Plot(302, 88)

    p = small().spectrum(spec([(0.2, 0.03, 0.7), (0.5, 0.13, 0.55), (0.82, 0.02, 0.8)]), CYAN)
    tile(0, p, "See", "Spectrum and waterfall")
    tile(1, small().wave(speech(160), GREEN, 0.5, 0.4, 2.4), "Listen", "AM, FM, single sideband, Morse")
    p = small()
    p.add(rect(10, 12, 282, 64, "#15331f", 8)).label(151, 41, "RADIO ONE", GREEN, 22, weight=700)
    p.label(151, 64, "Now playing: a song", GREEN, 15)
    tile(2, p, "Read", "FM stereo with RDS names")
    p = small()
    for i in range(12):
        for j in range(5):
            p.add(rect(12 + i * 23.4, 8 + j * 15, 20, 11, [CYAN, GREEN, ORANGE][(i * 7 + j * 5) % 3], 2, opacity=0.35 + 0.6 * ((i * 5 + j * 3) % 7) / 7))
    tile(3, p, "Decode", "DAB+ digital radio, cable TV")
    p = small()
    for cx, c in ((62, CYAN), (112, PINK), (168, ORANGE), (232, GREEN)):
        p.add(path(np.linspace(-46, 46, 40) + cx, 76 - 58 * (1 - np.linspace(-1, 1, 40) ** 2), c, 2.2, c, 76, 0.18))
    tile(4, p, "Discover", "Wi-Fi and Bluetooth around you")
    p = small()
    y = bits_wave([1, 0, 1, 1, 0, 0, 1, 0, 1, 1, 0, 1], 14)
    p.wave(y, YELLOW, 0.5, 0.32, 2.4)
    for i in range(12):
        p.add(line((0.03 + 0.94 * (i + 0.5) / 12) * 302, 8, (0.03 + 0.94 * (i + 0.5) / 12) * 302, 80, "#33496b", 1, "3 3"))
    tile(5, p, "Measure", "Test signals, levels, frequency")
    document("overview", w, 1338, "From the air to your screen",
             "The antenna hears everything at once. The SDR amplifies, tunes and measures a slice of the spectrum. Its output is I/Q data, "
             "two numbers for each moment. From it the app makes the spectrum, sound, text, digital radio, network lists and measurements.", b)


def iq():
    steps = []
    p = Plot()
    cx, cy, r = p.plane(62, 62, 44)
    a = 0.85
    p.add(f'<circle cx="{cx}" cy="{cy}" r="{r}" fill="none" stroke="{GREY}" stroke-width="1.5"/>')
    ex, ey = cx + r * np.cos(a), cy - r * np.sin(a)
    p.add(line(cx, cy, ex, cy, CYAN, 5), line(ex, cy, ex, ey, ORANGE, 5), arrow(cx, cy, ex, ey, TEXT, 3))
    p.label(cx + 15, cy + 19, "I", CYAN, 17, weight=700).label(ex + 12, cy - 12, "Q", ORANGE, 17, weight=700)
    p.label(178, 50, "I = 0.66", CYAN, 18).label(178, 78, "Q = 0.75", ORANGE, 18)
    steps.append((p, "One sample is an arrow", ["I tells how far it points right,", "Q how far it points up. Together:", "a length and a direction."]))
    p = Plot()
    t = np.linspace(0, 1, 160)
    p.wave(np.cos(2 * np.pi * 2.5 * t), CYAN, 0.27, 0.19, x0=0.12).wave(np.sin(2 * np.pi * 2.5 * t), ORANGE, 0.74, 0.19, x0=0.12)
    p.label(14, 39, "I", CYAN, 17, weight=700).label(14, 98, "Q", ORANGE, 17, weight=700)
    steps.append((p, "The arrow turns", ["A steady radio wave makes it turn", "at a steady speed. I and Q are its", "shadows on the two axes."]))
    p = Plot()
    for cx, s, c, lab in ((62, -1, PINK, "below"), (174, 1, GREEN, "above")):
        a = np.linspace(0.3, 5.0, 40)
        p.add(path(cx + 36 * np.cos(a), 54 - s * 36 * np.sin(a), c, 3))
        e = a[-1]
        p.add(arrow(cx + 36 * np.cos(e - 0.25), 54 - s * 36 * np.sin(e - 0.25), cx + 36 * np.cos(e + .1), 54 - s * 36 * np.sin(e + .1), c, 3))
        p.label(cx, 114, lab, c, 15)
    steps.append((p, "Why two numbers?", ["The turning direction tells above", "from below the tuned frequency.", "One number alone could not."]))
    p = Plot()
    for i, (s, c) in enumerate((("LENGTH = strength", CYAN), ("SPEED = frequency", ORANGE), ("ANGLE = phase", GREEN))):
        p.add(rect(12, 9 + i * 37, 212, 31, c, 6, c, 1.2, 0.22)).label(118, 30 + i * 37, s, TEXT, 16)
    steps.append((p, "Three things to change", ["Every transmitter changes the", "length, the speed or the angle to", "send its message."]))
    flow("iq", "What is I/Q data?", "Each sample is an arrow, drawn with two numbers", steps)


def modulation():
    """Gallery: how a message gets onto the arrow."""
    b = head("Six ways to send a message", "What a transmitter changes, and who uses it")
    bits = [1, 0, 1, 1, 0]
    t = np.linspace(0, 1, 200)
    msg = np.sin(2 * np.pi * 1.5 * t)
    tiles = []
    p = Plot().wave((0.55 + 0.45 * msg) * np.sin(2 * np.pi * 18 * t), CYAN, 0.5, 0.42, 1.6).wave(0.55 + 0.45 * msg, YELLOW, 0.5, 0.42, 2.2)
    tiles.append((p, "AM", "The strength", "shortwave, aircraft"))
    p = Plot().wave(np.sin(2 * np.pi * (14 * t) + 9 * np.cumsum(msg) / 20), CYAN, 0.62, 0.3, 1.8).wave(msg, YELLOW, 0.17, 0.1, 2.0)
    tiles.append((p, "FM", "The frequency", "radio, walkie-talkies"))
    f = np.repeat([1.0 if x else -1.0 for x in bits], 40)
    p = Plot().wave(np.sin(2 * np.pi * np.cumsum(13 + 6 * f) / 200), CYAN, 0.64, 0.28, 1.8)
    for i, x in enumerate(bits):
        p.label((0.03 + 0.94 * (i + 0.5) / 5) * PW, 26, str(x), YELLOW, 17, weight=700)
    tiles.append((p, "FSK", "One frequency for 1, one for 0", "Bluetooth, sensors"))
    p = Plot().wave(np.sin(2 * np.pi * 10 * t + np.repeat([0 if x else np.pi for x in bits], 40)), CYAN, 0.64, 0.28, 1.8)
    for i, x in enumerate(bits):
        p.label((0.03 + 0.94 * (i + 0.5) / 5) * PW, 26, str(x), YELLOW, 17, weight=700)
    tiles.append((p, "PSK", "The angle jumps", "RDS, satellites"))
    p = Plot()
    p.plane(r=52)
    p.points(constellation(16, 0.035, 420), CYAN, 1.8, scale=46)
    tiles.append((p, "QAM", "Strength and angle together", "cable TV, fast Wi-Fi"))
    p = Plot()
    x = np.linspace(-1, 1, 220)
    for i in range(9):
        c = [CYAN, GREEN, ORANGE][i % 3]
        y = np.sinc((x - (i - 4) * 0.2) / 0.2) ** 2
        p.spectrum(y * 0.9, c, 1.5, opacity=0.1)
    p.axis()
    tiles.append((p, "OFDM", "Many slow carriers at once", "DAB+, Wi-Fi, 4G and 5G"))
    y0 = 94
    cw, ch = 298, 236
    for i, (p, name, how, who) in enumerate(tiles):
        x, y = 14 + (i % 2) * (cw + 16), y0 + (i // 2) * (ch + 14)
        b += [rect(x, y, cw, ch, CARD, 14, LINE), p.svg(x + 31, y + 14), text(x + 20, y + 170, name, 23, CYAN, 700),
              text(x + 20, y + 196, how, 18, TEXT), text(x + 20, y + 221, who, 17, SOFT)]
    document("modulation", W, y0 + 3 * (ch + 14) + 4, "Six ways to send a message",
             " ".join(f"{n}: {h}; used by {w}." for _, n, h, w in tiles), b)


def noise_states():
    """The same noise on 4, 16, 64 and 256 states; points that are read wrongly are marked."""
    snr_db = 22
    r = np.random.default_rng(22)               # its own numbers, so the other diagrams stay as they are
    b = head("Same noise, more states", f"Signal {snr_db} dB above the noise. Pink: read as the wrong state")
    cw, ch, y0, n = 298, 230, 94, 1600
    said = []
    for i, (order, name) in enumerate(((4, "QPSK"), (16, "16-QAM"), (64, "64-QAM"), (256, "256-QAM"))):
        side = int(np.sqrt(order))
        z = (r.integers(0, side, n) * 2 - side + 1) + 1j * (r.integers(0, side, n) * 2 - side + 1)
        power = 2 * (order - 1) / 3             # mean of |z|^2 on this grid
        sigma = np.sqrt(power / 10 ** (snr_db / 10) / 2)
        got = z + sigma * (r.normal(size=n) + 1j * r.normal(size=n))
        near = [np.clip(np.round((v + side - 1) / 2), 0, side - 1) * 2 - side + 1 for v in (got.real, got.imag)]
        wrong = (near[0] != z.real) | (near[1] != z.imag)
        p = Plot(270, 150)
        scale = 50 / np.sqrt(power)             # the same mean power in all four
        p.points(got[~wrong], CYAN, 1.3, scale=scale).points(got[wrong], PINK, 1.7, scale=scale, opacity=1)
        share = wrong.mean()
        result = "no errors" if not share else f"{share:.1%} wrong" if share < 0.1 else f"{share:.0%} wrong"
        x, y = 14 + (i % 2) * (cw + 16), y0 + (i // 2) * (ch + 14)
        b += [rect(x, y, cw, ch, CARD, 14, LINE), p.svg(x + 14, y + 14), text(x + 18, y + 192, f"{order} states ({name})", 20, TEXT, 700),
              text(x + 18, y + 217, result, 18, PINK if share else GREEN)]
        said.append(f"{order} states ({name}): {result}.")
    document("noise", W, y0 + 2 * (ch + 14) + 4, "Same noise, more states",
             f"With the signal {snr_db} dB above the noise, before error correction. " + " ".join(said), b)


def tuning():
    parts = [(0.16, 0.03, 0.6), (0.36, 0.07, 0.45), (0.7, 0.08, 0.65), (0.9, 0.02, 0.75)]
    s1 = pick(parts, 0.63, 0.77, ((0.5, "0 Hz"), (0.7, "station")))
    moved = [(c - 0.2, w, h) for c, w, h in parts]
    s2 = Plot().spectrum(spec(moved), CYAN).axis(ticks=((0.5, "0 Hz"),))
    s2.add(arrow(160, 20, 126, 20, YELLOW, 3))
    s3 = Plot().spectrum(spec(moved), GREY, opacity=0.12)
    s3.spectrum(spec([(0.5, 0.08, 0.65)], floor=0.0), CYAN).band(0.41, 0.59).axis(ticks=((0.5, "0 Hz"),))
    s4 = Plot()
    t = np.linspace(0, 1, 160)
    y = speech(160, 2)
    s4.wave(y, GREY, 0.27, 0.19, 1.2).wave(y, CYAN, 0.73, 0.19, 1.2)
    k = np.arange(0, 160, 3)
    s4.add(dots((0.03 + 0.94 * k / 159) * PW, (0.27 - 0.19 * y[k]) * PH, SOFT, 1.8))
    k = np.arange(0, 160, 16)
    s4.add(dots((0.03 + 0.94 * k / 159) * PW, (0.73 - 0.19 * y[k]) * PH, YELLOW, 3))
    s5 = Plot().cells([("AM", 1, CYAN), ("FM", 1, CYAN), ("SSB", 1, CYAN), ("CW", 1, CYAN)], 16, 40, size=16)
    s5.cells([("DAB+", 1, GREEN), ("Wi-Fi", 1, GREEN), ("BT", 1, GREEN)], 68, 40, size=16)
    flow("tuning", "Tuning in software", "How one station is cut out of the I/Q data", [
        (s1, "Everything in the slice", ["The I/Q data holds all signals in", "the slice. You choose one with the", "channel frequency."]),
        (s2, "Shift it to the middle", ["Each arrow is turned back a little.", "This moves the whole spectrum", "until your station is at 0 Hz."]),
        (s3, "Filter", ["A digital filter keeps the channel", "and throws its neighbours away."]),
        (s4, "Fewer samples", ["A narrow signal needs fewer", "samples: from millions down to", "48,000 to 192,000 a second."]),
        (s5, "On to the demodulator", ["What is left is one clean signal.", "Now its message can be read, in", "a way that depends on the mode."]),
    ])


def spectrum_view():
    t = np.linspace(0, 1, 160)
    x = 0.45 * np.sin(2 * np.pi * 6 * t) + 0.3 * np.sin(2 * np.pi * 17 * t) + 0.12 * smooth(noise(160), 2)
    s1 = Plot().wave(x, CYAN, 0.5, 0.42)
    win = np.blackman(160)
    s2 = Plot().wave(x * win, CYAN, 0.5, 0.42).wave(win * 0.95, YELLOW, 0.5, 0.42, 1.6).wave(-win * 0.95, YELLOW, 0.5, 0.42, 1.6)
    s3 = Plot()
    for i, (h, c) in enumerate(zip([0.1, 0.12, 0.8, 0.13, 0.1, 0.55, 0.12, 0.1], [CYAN] * 8)):
        s3.add(rect(16 + i * 26.5, 104 - 90 * h, 20, 90 * h, c, 3, opacity=0.8))
    s3.axis()
    s3.label(PW / 2, 119, "frequency", size=13)
    full = spec([(0.25, 0.015, 0.75), (0.62, 0.05, 0.5)], floor=0.16)
    s4 = Plot().spectrum(full, CYAN).axis()
    for y, l in ((22, "-20"), (56, "-60"), (90, "-100")):
        s4.add(line(8, y, PW - 8, y, "#22344f")).label(22, y - 3, l, size=11)
    s5 = Plot()
    cols, rows = 46, 14
    cmap = [(0.0, "#0b1a3a"), (0.25, "#123a7a"), (0.45, "#1f9bb5"), (0.65, "#ffd54f"), (0.85, "#ff7043")]
    for j in range(rows):
        on = 1 if j % 7 < 5 else 0
        row = spec([(0.25, 0.03, 0.7), (0.62, 0.06, 0.5 * on)], cols, 0.12, seed=j + 20)
        run, start = None, 0
        for i in range(cols + 1):
            c = None if i == cols else [col for lim, col in cmap if row[i] >= lim or lim == 0.0][-1]
            if c != run:
                if run:
                    s5.add(rect(7 + start * 4.83, 7 + j * 7.86, (i - start) * 4.83 + 0.3, 8.1, run))
                run, start = c, i
    flow("spectrum", "Spectrum and waterfall", "How the picture on the screen is made", [
        (s1, "Take a short piece", ["A few thousand samples in a row,", "with all signals on top of each", "other."]),
        (s2, "Fade the ends", ["Both ends are faded out, so that", "the cut itself doesn't show up as", "a false signal."]),
        (s3, "Sort by frequency", ["The Fourier transform (FFT) asks", "for each frequency: how much of", "this is in there?"]),
        (s4, "Show it in decibels", ["Strong signals are millions of", "times stronger than weak ones. The", "dB scale shows both."]),
        (s5, "Line after line", ["Each new line pushes the older", "ones down, colour shows strength:", "that is the waterfall."]),
    ])


# ---------------------------------------------------------------- the voice modes

def am():
    n = 220
    t = np.linspace(0, 1, n)
    a = speech(n, 1)
    env = 0.55 + 0.42 * a
    s1 = pick([(0.5, 0.012, 0.8), (0.43, 0.09, 0.2), (0.57, 0.09, 0.2), (0.12, 0.012, 0.6), (0.9, 0.012, 0.5)], 0.36, 0.64, ((0.5, "0 Hz"),))
    z = env * np.exp(1j * 2 * np.pi * 14 * t)
    s2 = Plot().wave(z.real, CYAN, 0.5, 0.45, 1.4).wave(env, YELLOW, 0.5, 0.45, 2.6)
    s3 = Plot().wave(env - 0.55, YELLOW, 0.5, 0.85, 2.4)
    s3.add(line(8, PH / 2, PW - 8, PH / 2, SOFT, 1, "4 4"))
    flow("am", "AM", "The message is in the strength", [
        (s1, "Pick the channel", ["In the middle the carrier, on both", "sides the sound. A filter removes", "the neighbours."]),
        (s2, "Measure the length", ["For every sample: how long is the", "I/Q arrow? Which way it points", "doesn't matter."]),
        (s3, "Remove the carrier", ["The constant part is taken away.", "The volume is set automatically."]),
        (speaker(a), "Sound", ["What is left is the voice or the", "music itself."]),
    ])


def nfm():
    n = 220
    a = speech(n, 2)
    s1 = pick([(0.5, 0.16, 0.6), (0.15, 0.1, 0.35), (0.88, 0.08, 0.5)], 0.39, 0.61, ((0.5, "0 Hz"),))
    s2 = Plot()
    cx, cy, r = s2.plane(60, 72, 40)
    ang = np.cumsum(np.r_[0.3, np.full(6, 0.62)])
    s2.points(np.exp(1j * ang), CYAN, 3.4, cx, cy, r)
    s2.add(arrow(cx, cy, cx + r * np.cos(ang[2]), cy - r * np.sin(ang[2]), CYAN), arrow(cx, cy, cx + r * np.cos(ang[3]), cy - r * np.sin(ang[3]), TEXT))
    cx, cy, r = s2.plane(176, 72, 40)
    ang = np.cumsum(np.r_[0.3, np.full(14, 0.24)])
    s2.points(np.exp(1j * ang), ORANGE, 3.4, cx, cy, r)
    s2.add(arrow(cx, cy, cx + r * np.cos(ang[4]), cy - r * np.sin(ang[4]), ORANGE), arrow(cx, cy, cx + r * np.cos(ang[5]), cy - r * np.sin(ang[5]), TEXT))
    s2.label(60, 18, "fast", CYAN, 15).label(176, 18, "slow", ORANGE, 15)
    rough = a + 0.16 * noise(n)
    s3 = Plot().wave(rough * 0.8, CYAN, 0.5, 0.42, 1.4)
    s4 = Plot().wave(rough * 0.8, GREY, 0.5, 0.42, 1.0).wave(a * 0.8, YELLOW, 0.5, 0.42, 2.6)
    flow("nfm", "FM (narrow)", "The message is in the frequency", [
        (s1, "Pick the channel", ["A filter keeps one radio channel,", "usually 12.5 or 25 kHz wide."]),
        (s2, "Compare two arrows", ["How far did the arrow turn since", "the last sample? A big turn is a", "high frequency, a small one a low."]),
        (s3, "Turn after turn", ["These turns, one after the other,", "already are the sound, with hiss."]),
        (s4, "Keep the voice", ["A filter removes everything above", "3 kHz. Speech doesn't need it."]),
        (speaker(a), "Sound", ["The strength never mattered, so", "crackling and fading are hardly", "heard."]),
    ])


def wfm():
    n = 260
    x = np.linspace(0, 60, n)
    r = np.random.default_rng(5)
    y = np.where(x < 15, 0.62 * np.exp(-x / 14), 0) + np.where((x > 23) & (x < 53), 0.36 * np.exp(-np.abs(x - 38) / 13), 0) \
        + np.where(np.abs(x - 57) < 2.2, 0.17, 0)
    y = y * (1 + 0.3 * r.normal(size=n)) + 0.03
    y[np.argmin(abs(x - 19))] = 0.8
    s1 = pick([(0.5, 0.3, 0.6), (0.08, 0.16, 0.35), (0.95, 0.12, 0.5)], 0.31, 0.69, ((0.5, "0 Hz"),))
    m = speech(n, 3) * 0.5 + 0.3 * np.sin(2 * np.pi * 34 * np.linspace(0, 1, n)) * speech(n, 1) + 0.12 * np.sin(2 * np.pi * 19 * np.linspace(0, 1, n))
    s2 = Plot().wave(m, CYAN, 0.5, 0.45, 1.6)
    s3 = Plot().spectrum(y, CYAN, 1.4)
    for f0, f1, c in ((0, 15, GREEN), (18, 20, YELLOW), (23, 53, ORANGE), (54.4, 59.6, PINK)):
        s3.band(f0 / 60, f1 / 60, c)
    s3.axis(ticks=((7 / 60, "L+R"), (19 / 60, "19"), (38 / 60, "L-R"), (57 / 60, "RDS")))
    t = np.linspace(0, 1, 200)
    s4 = Plot().wave(np.sin(2 * np.pi * 4 * t), YELLOW, 0.27, 0.18, 2.4, 0.26).wave(np.sin(2 * np.pi * 8 * t), ORANGE, 0.73, 0.18, 2.4, 0.26)
    s4.label(31, 38, "19 kHz", YELLOW, 14).label(31, 95, "38 kHz", ORANGE, 14)
    s5 = Plot()
    s5.cells([("L+R", 1, GREEN), ("+", 0.35, PLOT), ("L-R", 1, ORANGE), ("=", 0.35, PLOT), ("Left", 1, CYAN)], 18, 36, size=15)
    s5.cells([("L+R", 1, GREEN), ("–", 0.35, PLOT), ("L-R", 1, ORANGE), ("=", 0.35, PLOT), ("Right", 1, YELLOW)], 70, 36, size=15)
    flow("wfm-stereo", "FM radio in stereo", "One signal, four things inside", [
        (s1, "Pick the station", ["About 200 kHz wide, sixteen times", "as much as a walkie-talkie."]),
        (s2, "Measure the turning", ["As with narrow FM, the turn from", "sample to sample is the message.", "But it is more than sound."]),
        (s3, "Look inside", ["Left plus right, a pilot tone at", "19 kHz, left minus right, and", "the RDS data at 57 kHz."]),
        (s4, "Follow the pilot tone", ["The app locks onto the pilot and", "doubles it. That is the key to", "the hidden L-R part."]),
        (s5, "Add and subtract", ["Adding the two gives the left", "channel, subtracting the right."]),
        (speaker(speech(200, 1), speech(200, 4)), "Stereo sound", ["A treble filter undoes what the", "transmitter boosted. Without a", "pilot tone you hear mono."]),
    ])


def rds():
    n = 260
    x = np.linspace(0, 60, n)
    y = np.where(x < 15, 0.5 * np.exp(-x / 14), 0) + np.where((x > 23) & (x < 53), 0.3 * np.exp(-np.abs(x - 38) / 13), 0) + 0.03
    y = y * (1 + 0.3 * np.random.default_rng(5).normal(size=n))
    y[np.argmin(abs(x - 19))] = 0.7
    s1 = Plot().spectrum(y, GREY, 1.4, opacity=0.2)
    s1.spectrum(np.where(np.abs(x - 57) < 2.2, 0.32, 0), PINK, 1.6).band(0.905, 0.995, PINK).axis(ticks=((0.33, "19"), (0.64, "38"), (0.93, "57 kHz")))
    s2 = Plot()
    s2.plane(r=52)
    s = rng.choice([-1, 1], 260) * (0.8 + 0.1 * noise(260)) + 1j * 0.1 * noise(260)
    s2.points(s, PINK, 2.2, scale=52)
    s2.label(66, 28, "–", TEXT, 20).label(170, 28, "+", TEXT, 20)
    bits = [1, 0, 0, 1, 1, 0]
    ph = np.concatenate([np.r_[np.full(14, v), np.full(14, -v)] for v in [1 if b else -1 for b in bits]])
    s3 = Plot().wave(smooth(ph, 8) + 0.06 * noise(len(ph)), PINK, 0.45, 0.33, 2)
    for i in range(1, 6):
        s3.add(line((0.03 + 0.94 * i / 6) * PW, 8, (0.03 + 0.94 * i / 6) * PW, 100, GREY, 1, "3 3"))
    for i, b in enumerate(bits):
        s3.label((0.03 + 0.94 * (i + 0.5) / 6) * PW, 119, str(b), YELLOW, 15, weight=700)
    s4 = Plot()
    for i, l in enumerate("ABCD"):
        s4.cells([(f"{l}  16 bits data", 16, CYAN), ("10 check", 10, ORANGE)], 7 + i * 28.5, 24, size=13)
    s5 = Plot().add(rect(12, 16, 212, 92, "#15331f", 10))
    s5.label(118, 53, "RADIO 1", GREEN, 28, weight=700).label(118, 86, "Now: Demo Song", GREEN, 16)
    flow("rds", "RDS", "Text hidden in an FM station", [
        (s1, "Pick 57 kHz", ["Above the sound, too high to hear,", "sits a weak data signal. It is", "shifted to 0 and filtered."]),
        (s2, "Plus or minus", ["The arrow only points one way or", "the other. A loop holds it on the", "horizontal axis."]),
        (s3, "Read the bits", ["1187.5 bits a second. Each bit has", "two halves of opposite sign. The", "change between bits counts."]),
        (s4, "Check and repair", ["Four blocks make a group. Ten", "check bits in each show errors", "and repair small ones."]),
        (s5, "Name, text, time", ["A name arrives two letters at a", "time, so it takes a second or two", "to appear."]),
    ])


def ssb():
    n = 220
    a = speech(n, 5)
    voice = [(0.6, 0.16, 0.5), (0.56, 0.04, 0.2)]
    s1 = pick(voice + [(0.3, 0.12, 0.4), (0.92, 0.08, 0.45)], 0.51, 0.7, ((0.5, "0 Hz"),))
    s2 = Plot().spectrum(spec([(0.3, 0.12, 0.4), (0.4, 0.05, 0.25), (0.92, 0.08, 0.45)], floor=0.1), GREY, opacity=0.12)
    s2.spectrum(np.where(np.linspace(0, 1, 150) > 0.5, spec(voice, floor=0), 0), CYAN).band(0.51, 0.7).axis(ticks=((0.25, "LSB"), (0.5, "0"), (0.62, "USB")))
    t = np.linspace(0, 1, n)
    s3 = Plot().wave(a, CYAN, 0.28, 0.2, 2.4, 0.12).wave(np.roll(a, 9), GREY, 0.74, 0.2, 1.4, 0.12)
    s3.label(14, 40, "I", CYAN, 17, weight=700).label(14, 98, "Q", GREY, 17, weight=700)
    flow("ssb", "Single sideband (USB, LSB)", "Half a signal, all of the message", [
        (s1, "Pick the channel", ["No carrier, and only one half of", "an AM signal: above (USB) or below", "(LSB) the tuned frequency."]),
        (s2, "Keep one side", ["I and Q know above from below. So", "a filter can remove the other side", "with everything in it."]),
        (s3, "Take I", ["With one side left, I alone is", "the sound. Q isn't needed any", "more."]),
        (speaker(a), "Sound", ["Tuned a little off, the voice", "sounds like a duck. Tune until it", "sounds natural."]),
    ])


def cw():
    n = 300
    key = np.zeros(n)
    x = 12
    for ch in "-.-. --.-":
        if ch == " ":
            x += 14
            continue
        d = 27 if ch == "-" else 9
        key[x:x + d] = 1
        x += d + 9
    key = smooth(key, 5)
    t = np.arange(n) / n
    s1 = pick([(0.5, 0.008, 0.8), (0.58, 0.008, 0.5), (0.4, 0.008, 0.4), (0.8, 0.01, 0.6)], 0.46, 0.54, ((0.5, "one station"),))
    s2 = Plot().wave(key * np.cos(2 * np.pi * 3 * t) * 0.9 + 0.3 * smooth(noise(n), 3), GREY, 0.27, 0.2, 1.2)
    s2.wave(key * 0.9 + 0.05 * smooth(noise(n), 6), CYAN, 0.88, 0.3, 2.2)
    s3 = Plot().wave(key * np.sin(2 * np.pi * 60 * t), YELLOW, 0.4, 0.3, 1.3)
    s3.label(PW * 0.3, 112, "C", TEXT, 18, weight=700).label(PW * 0.72, 112, "Q", TEXT, 18, weight=700)
    flow("cw", "Morse code (CW)", "A carrier, switched on and off", [
        (s1, "Pick the signal", ["Morse is so narrow that many", "stations fit where one voice", "would."]),
        (s2, "Filter very tightly", ["Only 100 to 600 Hz pass. Most of", "the noise is gone, so that very", "weak signals can be heard."]),
        (s3, "Make it a tone", ["A bare carrier is silent. Shifted", "by 750 Hz it becomes a tone you", "can hear."]),
        (speaker(key * np.sin(2 * np.pi * 26 * t)), "Beeps", ["Your ear reads the letters. (The", "Windows app has a test mode that", "reads Morse, too.)"]),
    ])


# ---------------------------------------------------------------- digital

def dab():
    s1 = Plot().spectrum(spec([(0.5, 0.62, 0.66)], n=190, floor=0.1), CYAN, 1.4).axis(ticks=((0.5, "1.5 MHz"),))
    n = 700
    env = np.where((np.arange(n) % 280) < 34, 0.04, 0.85)
    s2 = Plot().wave(env * np.clip(noise(n) * 0.5, -1, 1), CYAN, 0.45, 0.42, 0.8)
    for x in (17, 297, 577):
        s2.add(arrow((0.03 + 0.94 * x / n) * PW, 114, (0.03 + 0.94 * x / n) * PW, 66, YELLOW, 2.5))
    s3 = Plot()
    r = np.random.default_rng(4)
    for i in range(27):
        s3.add(line(14 + i * 8, 100, 14 + i * 8, 100 - 66 * (0.75 + 0.2 * r.random()), [CYAN, GREEN, ORANGE][i % 3], 3.5))
    s3.axis(0.82)
    s3.label(PW / 2, 118, "1536 carriers", size=14)
    s4 = Plot()
    s4.plane(r=52)
    q = np.exp(1j * (np.pi / 4 + np.pi / 2 * rng.integers(0, 4, 420)))
    s4.points(q * (0.85 + 0.09 * noise(420)) * np.exp(1j * 0.13 * noise(420)), CYAN, 2, scale=52)
    s5 = Plot()
    r = np.random.default_rng(2)
    for j in range(5):
        for i in range(14):
            bad = (i, j) in ((3, 1), (4, 1), (9, 3))
            s5.add(rect(10 + i * 15.6, 10 + j * 21.5, 13, 17, PINK if bad else GREEN, 3, opacity=0.95 if bad else 0.3 + 0.3 * r.random()))
    s6 = Plot().cells([("Station 1", 1, GREY), ("Station 2", 1.3, GREEN), ("3", 0.6, GREY), ("4", 0.6, GREY)], 12, 34, size=13)
    s6.add(arrow(112, 49, 112, 70, GREEN, 3))
    s6.cells([("sound", 1, GREEN), ("text", 0.8, GREEN), ("picture", 1, GREEN)], 76, 34, size=14)
    flow("dab", "DAB+ digital radio", "A dozen stations in one signal", [
        (s1, "Take the whole block", ["Several stations share a flat", "block 1.5 MHz wide, the ensemble."]),
        (s2, "Find the beat", ["Ten times a second the transmitter", "is silent for a moment. There a", "new frame begins."]),
        (s3, "Split the carriers", ["1536 slow carriers side by side.", "The Fourier transform (FFT)", "separates them all at once."]),
        (s4, "Compare with before", ["How far has each carrier turned", "since the last symbol? Four", "answers, so two bits each."]),
        (s5, "Repair the damage", ["The bits were sent shuffled, with", "extra ones. So scattered errors", "can be found and mended."]),
        (s6, "Pick your station", ["Only its part is decoded: sound", "(AAC), text and pictures. Too many", "errors and it goes silent."]),
    ])


def wifi_ofdm():
    n = 300
    env = np.full(n, 0.06)
    for a, d in ((20, 26), (54, 8), (110, 70), (188, 8), (236, 40)):
        env[a:a + d] = 0.8
    s1 = Plot().wave(env * np.clip(noise(n) * 0.45, -1, 1), CYAN, 0.45, 0.45, 1)
    s1.label(PW / 2, 118, "packets", size=14)
    pre = np.tile(np.sin(2 * np.pi * np.arange(16) / 16) + 0.6 * np.sin(2 * np.pi * 3 * np.arange(16) / 16 + 1), 6)
    y = np.r_[0.05 * noise(14), pre * 0.55, 0.42 * noise(90)]
    s2 = Plot().wave(np.clip(y, -1, 1), GREY, 0.42, 0.36, 1.3).add(path((0.03 + 0.94 * np.arange(14, 110) / 199) * PW, (0.42 - 0.36 * np.clip(y[14:110], -1, 1)) * PH, YELLOW, 2))
    s2.label(PW * 0.3, 116, "always the same", YELLOW, 14)
    s3 = Plot()
    z = constellation(16, 0.05, 230)
    ph = rng.uniform(-1, 1, 230) * 0.9
    s3.plane(62, 62, 46)
    s3.points(z * np.exp(1j * ph) * (1 + 0.2 * np.sin(3 * ph)), PINK, 1.8, 62, 62, 31)
    s3.plane(180, 62, 42)
    s3.points(z, GREEN, 1.8, 180, 62, 38)
    s3.add(arrow(114, 62, 132, 62, TEXT, 2.5))
    s4 = Plot().cells([("0", 1, CYAN), ("1", 1, CYAN), ("?", 1, PINK), ("0", 1, CYAN), ("1", 1, CYAN), ("?", 1, PINK), ("0", 1, CYAN)], 12, 34, size=17)
    s4.add(arrow(118, 49, 118, 72, GREEN, 3))
    s4.cells([(b, 1, GREEN) for b in "0110110"], 78, 34, size=17)
    s5 = Plot()
    for i, (a, b) in enumerate((("Name", "HomeNet"), ("Channel", "36"), ("Security", "WPA3"))):
        s5.add(rect(10, 9 + i * 37, 216, 32, GREEN, 6, opacity=0.18)).label(22, 31 + i * 37, a, SOFT, 15, "start").label(214, 31 + i * 37, b, TEXT, 16, "end", 700)
    flow("wifi", "Wi-Fi (802.11a/g/n/ac/ax)", "Short bursts, many carriers", [
        (s1, "Find the packets", ["The app takes 20 MHz at once and", "looks for sudden bursts of power."]),
        (s2, "Find the start", ["Each packet begins with a pattern", "known in advance. It gives the", "exact start and frequency."]),
        (s3, "Undo the room", ["Walls send echoes that turn and", "stretch the carriers. The known", "pattern shows how to correct it."]),
        (s4, "Repair the bits", ["Doubtful bits are worked out from", "their neighbours. A checksum then", "tells if all is right."]),
        (s5, "Read the label", ["Networks announce themselves about", "ten times a second. Encrypted", "contents stay closed."]),
    ])


BARKER = np.array([1, -1, 1, 1, -1, 1, 1, 1, -1, -1, -1])


def wifi_b():
    n = 300
    env = np.full(n, 0.1)
    env[60:240] = 0.55
    s1 = Plot().wave(np.clip(env * noise(n) * 0.5, -1, 1), CYAN, 0.45, 0.45, 1)
    s2 = Plot()
    s2.wave(np.repeat(BARKER, 6) * 0.8, YELLOW, 0.5, 0.3, 2.6)
    s2.label(PW / 2, 116, "11 chips, always the same", SOFT, 14)
    bits = np.array([1, 1, -1, 1, -1, -1])
    sig = np.concatenate([b * BARKER for b in bits]).astype(float) + 0.7 * noise(66)
    c = np.convolve(sig, BARKER[::-1], "full")[:70] / 11
    s3 = Plot().wave(c, CYAN, 0.5, 0.36, 1.8)
    k = np.arange(10, 66, 11)
    s3.add(dots((0.03 + 0.94 * k / 69) * PW, (0.5 - 0.36 * c[k]) * PH, YELLOW, 4.5))
    s4 = Plot().cells([("name", 1.5, GREEN), ("channel", 1.4, GREEN)], 20, 36, size=15).cells([("security", 1.5, GREEN), ("rates", 1.4, GREEN)], 68, 36, size=15)
    flow("wifi-b", "Wi-Fi, the old way (802.11b)", "One bit, spread over eleven", [
        (s1, "Find the packets", ["Many 2.4 GHz networks still use", "this slow way to announce", "themselves, as it reaches far."]),
        (s2, "Know the pattern", ["Each bit is sent as eleven quick", "steps, forwards for one value and", "upside down for the other."]),
        (s3, "Slide and compare", ["Where the pattern fits, a peak", "stands out of the noise. So even", "very weak signals can be read."]),
        (s4, "Read the label", ["The peaks give the bits, a", "checksum confirms them. The app", "reads 1 and 2 Mbit/s."]),
    ])


def ble():
    s1 = Plot().spectrum(spec([(0.75, 0.09, 0.65), (0.2, 0.07, 0.3)], floor=0.12), CYAN).band(0.68, 0.82).axis(ticks=((0.5, "tuned here"), (0.79, "signal")))
    s1.add(line(PW / 2, 10, PW / 2, 106, PINK, 2, "4 3"))
    bits = [0, 1, 0, 1, 0, 1, 1, 0, 1, 1, 0, 0]
    w = bits_wave(bits, 14, 13)
    s2 = Plot().wave(w * 0.8 + 0.07 * smooth(noise(len(w)), 3), CYAN, 0.44, 0.38, 2.2).add(line(8, PH * 0.44, PW - 8, PH * 0.44, SOFT, 1, "4 4"))
    for i, b in enumerate(bits):
        s2.label((0.03 + 0.94 * (i + 0.5) / 12) * PW, 118, str(b), YELLOW, 15, weight=700)
    s3 = Plot().cells([(str(b), 1, GREY) for b in [1, 0, 0, 1, 1, 0]], 10, 26, size=14)
    s3.cells([("8E 89 BE D6", 1, YELLOW)], 50, 34, x=30, w=176, size=18)
    s3.label(PW / 2, 108, "found: a packet starts here", SOFT, 14)
    s4 = Plot().cells([("data, mixed up", 1, PINK)], 10, 30, size=15).add(arrow(118, 43, 118, 64, GREEN, 3))
    s4.cells([("data", 2, GREEN), ("check: OK", 1.5, GREEN)], 72, 34, size=15)
    s5 = Plot()
    for i, (a, b) in enumerate((("Headphones", "-52 dB"), ("Watch", "-61 dB"), ("Sensor", "-74 dB"))):
        s5.add(rect(10, 9 + i * 37, 216, 32, GREEN, 6, opacity=0.18)).label(22, 31 + i * 37, a, TEXT, 16, "start").label(214, 31 + i * 37, b, SOFT, 15, "end")
    flow("ble", "Bluetooth Low Energy", "Devices that announce themselves", [
        (s1, "Listen beside it", ["The radio is tuned 5 MHz off, so", "that its own spike stays out of", "the way."]),
        (s2, "High or low", ["The frequency goes a little up for", "a 1 and down for a 0, a million", "times a second."]),
        (s3, "Find the start", ["All announcements begin with the", "same 32 bits. The app looks for", "them in the stream."]),
        (s4, "Unmix and check", ["The bits were scrambled in a way", "everybody knows. A checksum proves", "that they are right."]),
        (s5, "Who is there", ["Name, maker and services, as far", "as the device tells them."]),
    ])


def hop_plot(rows, seed, n):
    p = Plot()
    h = lanes(p, rows, 10, 104)
    r = np.random.default_rng(seed)
    for i in range(n):
        p.add(rect(14 + i * 208 / n, 10 + r.integers(0, rows) * h + 1, 208 / n, h - 2, CYAN, 1.5))
    return p


def ble_connections():
    s1 = hop_plot(20, 5, 22)
    s1.band(0.0, 1.0, YELLOW, 0.32, 0.72)
    s2 = Plot()
    r = np.random.default_rng(3)
    h = lanes(s2, 10, 8, 90)
    for i in range(7):
        k = r.integers(0, 10)
        x = 18 + i * 30
        s2.add(rect(x, 8 + k * h + 1, 9, h - 2, CYAN, 1.5), rect(x + 11, 8 + k * h + 1, 6, h - 2, ORANGE, 1.5))
    s2.label(PW / 2, 116, "question, answer", SOFT, 14)
    s3 = Plot().cells([("address?", 1.1, YELLOW), ("data", 1, GREY), ("check", 0.8, CYAN)], 14, 34, size=14)
    s3.add(arrow(198, 52, 60, 74, YELLOW, 2.5))
    s3.cells([("start value = same twice", 1, YELLOW)], 80, 32, size=15)
    s4 = Plot()
    for i, (a, b) in enumerate((("Every", "7.5 ms"), ("Speed", "2 Mbit/s"), ("Contents", "not shown"))):
        s4.add(rect(10, 9 + i * 37, 216, 32, GREEN, 6, opacity=0.18)).label(22, 31 + i * 37, a, SOFT, 15, "start").label(214, 31 + i * 37, b, TEXT, 16, "end", 700)
    flow("ble-connections", "Bluetooth connections", "Mice, keyboards and watches in use", [
        (s1, "Watch ten channels", ["Connected devices jump between 37", "channels. The app watches ten of", "them at once."]),
        (s2, "Catch the meetings", ["At regular times both sides meet", "for a moment. About one meeting in", "four falls into the ten."]),
        (s3, "Work out the address", ["Each connection has its own start", "value for the checksum. Two packets", "that give the same one confirm it."]),
        (s4, "The facts, no contents", ["How often they meet, how fast and", "how strong. What is sent stays", "encrypted and is dropped."]),
    ])


def bt_classic():
    s1 = hop_plot(26, 9, 30)
    s1.band(0.0, 1.0, YELLOW, 0.3, 0.55)
    s2 = Plot()
    n = 160
    corr = 0.1 * np.abs(smooth(noise(n), 3))
    corr[78:83] = [0.35, 0.8, 1.0, 0.8, 0.35]
    s2.spectrum(corr, YELLOW, 2, base=0.78).axis(0.78)
    s2.label(PW / 2, 116, "sync word found", SOFT, 14)
    s3 = Plot()
    for i in range(64):
        good = i == 37
        s3.add(rect(14 + (i % 16) * 13, 10 + (i // 16) * 21, 10.5, 17, GREEN if good else GREY, 2, opacity=1 if good else 0.35))
    s3.label(PW / 2, 114, "64 guesses, one stays", SOFT, 14)
    s4 = Plot()
    for i, (a, b) in enumerate((("Address part", "9A:3C:51"), ("Packets", "2-DH5"), ("Use", "music"))):
        s4.add(rect(10, 9 + i * 37, 216, 32, GREEN, 6, opacity=0.18)).label(22, 31 + i * 37, a, SOFT, 15, "start").label(214, 31 + i * 37, b, TEXT, 16, "end", 700)
    flow("bt-classic", "Classic Bluetooth", "Headphones and car kits", [
        (s1, "Catch the hopper", ["It jumps over 79 channels, 1600", "times a second. The app watches", "about 20 and catches a quarter."]),
        (s2, "Know the start", ["Every packet starts with a word", "made from part of the address. A", "match is hardly ever chance."]),
        (s3, "Guess the clock", ["The header is mixed with a clock", "the app doesn't know. It tries all", "64. Later packets show the right one."]),
        (s4, "What is going on", ["Part of the address, the kind of", "packets, and what they are likely", "used for. No contents."]),
    ])


def logitech():
    s1 = Plot().spectrum(spec([(0.12 + 0.152 * i, 0.07, 0.62 if i == 3 else 0.02) for i in range(6)], floor=0.13), CYAN)
    for i in range(6):
        s1.band(0.12 + 0.152 * i - 0.05, 0.12 + 0.152 * i + 0.05, GREEN if i == 3 else GREY)
    s1.axis(ticks=((0.5, "six channels"),))
    t = np.linspace(0, 1, 260)
    env = np.where((t > 0.2) & (t < 0.85), 0.85, 0.03)
    f = np.where(t < 0.5, 8, 8 + 5 * np.sign(np.sin(2 * np.pi * 14 * t)))
    s2 = Plot().wave(env * np.sin(2 * np.pi * np.cumsum(f) / 40), CYAN, 0.42, 0.34, 1.4)
    s2.label(PW * 0.36, 114, "carrier", YELLOW, 14).label(PW * 0.68, 114, "packet", CYAN, 14)
    s3 = Plot().cells([("01010101", 1, YELLOW), ("address", 1, CYAN), ("?", 0.7, GREY)], 14, 34, size=14)
    s3.cells([("checksum fits", 1, GREEN)], 72, 34, size=16)
    s4 = Plot()
    for i, (a, b) in enumerate((("Mouse", "125 / s"), ("Keyboard", "keep-alive"), ("Keys typed", "not shown"))):
        s4.add(rect(10, 9 + i * 37, 216, 32, GREEN, 6, opacity=0.18)).label(22, 31 + i * 37, a, TEXT, 16, "start").label(214, 31 + i * 37, b, SOFT, 15, "end")
    flow("logitech", "Logitech Unifying", "Older wireless mice and keyboards", [
        (s1, "Watch six channels", ["A mouse stays on one of 24", "channels. The app watches six at", "once and goes round."]),
        (s2, "Find the bursts", ["First a bare carrier for 48", "millionths of a second, then the", "packet at 2 Mbit/s."]),
        (s3, "Let the checksum decide", ["There is no fixed start word. Only", "a packet whose checksum fits is", "believed."]),
        (s4, "What kind, not what", ["Mouse or keyboard, how often and", "how strong. Keys and movements", "are thrown away."]),
    ])


def catv():
    s1 = Plot()
    y = spec([(0.09 + 0.165 * i, 0.145, h) for i, h in enumerate((0.55, 0.6, 0.62, 0.58, 0.52, 0.6))], n=220, floor=0.05)
    s1.spectrum(y, CYAN, 1.3).band(0.337, 0.503, YELLOW).axis(ticks=((0.42, "8 MHz"),))
    z = constellation(256, 0.012, 1500)
    s2 = Plot()
    e = np.convolve(z, [1, 0.12 + 0.1j, -0.08j, 0.06], "same") * np.exp(1j * rng.uniform(0, 6.28, 1500))
    s2.points(e * 0.9, PINK, 1.0, 62, 62, 37)
    s2.points(z, GREEN, 0.9, 176, 62, 45)
    s2.add(arrow(114, 62, 126, 62, TEXT, 2.5))
    s3 = Plot()
    s3.plane(68, r=50)
    s3.points(z, CYAN, 1.0, 68, scale=50)
    s3.add(rect(68 + 13.3 - 6.7, 62 - 16.6 - 3.4, 6.8, 6.8, "none", 0, YELLOW, 1.8), arrow(84, 45, 138, 45, YELLOW, 2))
    s3.label(184, 51, "10110010", YELLOW, 17)
    s4 = Plot()
    r = np.random.default_rng(12)
    for j in range(5):
        for i in range(14):
            bad = (i, j) in ((2, 2), (7, 0), (11, 3))
            s4.add(rect(10 + i * 15.6, 10 + j * 21.5, 13, 17, PINK if bad else GREEN, 3, opacity=0.95 if bad else 0.3 + 0.3 * r.random()))
    s5 = Plot().cells([("TV 1", 1, CYAN), ("TV 2", 1, CYAN), ("Radio", 1, GREEN), ("List", 1, ORANGE)], 14, 36, size=14)
    s5.add(arrow(148, 53, 148, 72, GREEN, 3))
    s5.cells([("sound", 1, GREEN)], 76, 34, x=100, w=96, size=15)
    flow("catv", "Cable TV (Windows app)", "Eight bits in every symbol", [
        (s1, "Pick a channel", ["A cable carries dozens of these", "8 MHz blocks. Each holds a dozen", "stations."]),
        (s2, "Clean it up", ["An adaptive filter learns to undo", "echoes from the cable, until 256", "points appear."]),
        (s3, "Read the points", ["Each point stands for eight bits.", "They are close together, so it", "takes a very clean signal."]),
        (s4, "Repair the packets", ["Every packet carries 16 extra", "bytes that can repair up to eight", "wrong ones."]),
        (s5, "Sort the packets", ["Labels tell which packet belongs", "to which station. The app lists", "them and plays free radio."]),
    ])


def lab():
    bits = [1, 0, 1, 0, 0, 1, 1, 0, 1, 1]
    n = 220
    t = np.linspace(0, 1, n)
    s1 = Plot().spectrum(spec([(0.38, 0.05, 0.62), (0.62, 0.05, 0.62)], floor=0.12), CYAN).axis(ticks=((0.38, "0"), (0.62, "1")))
    w = bits_wave(bits, 22, 15)
    s2 = Plot().wave(w * 0.8 + 0.08 * smooth(noise(n), 3), CYAN, 0.44, 0.38, 2)
    for i, b in enumerate(bits):
        s2.label((0.03 + 0.94 * (i + 0.5) / 10) * PW, 118, str(b), YELLOW, 15, weight=700)
    s3 = Plot()
    r = np.random.default_rng(8)
    long = bits_wave(list(r.integers(0, 2, 60)), 22, 17) + 0.05 * smooth(noise(1320), 3)
    for k in range(3, 55, 2):
        s3.wave(long[k * 22 - 11:k * 22 + 33], CYAN, 0.5, 0.36, 0.9)
    s3.add(line(PW * 0.5, 8, PW * 0.5, 116, YELLOW, 2, "4 4"))
    s4 = Plot().cells([("AAAA", 1, GREY), ("2DD4", 1, YELLOW), ("len", 0.7, CYAN)], 14, 34, size=15)
    s4.cells([("message", 1.6, GREEN), ("CRC-16", 1.1, ORANGE)], 70, 34, size=15)
    s5 = Plot().add(rect(12, 16, 212, 92, "#15331f", 10)).label(118, 58, "HELLO", GREEN, 30, weight=700).label(118, 88, "checksum OK", GREEN, 16)
    flow("lab", "Test signals (Windows app)", "How simple remote controls work", [
        (s1, "Two frequencies", ["A small transmitter jumps between", "two frequencies: one stands for 0,", "one for 1 (FSK)."]),
        (s2, "Follow the frequency", ["The turn from sample to sample", "shows where it is right now, just", "as in FM."]),
        (s3, "Find the best moment", ["Many symbols drawn on top of each", "other look like an eye. The bit is", "read where it is widest."]),
        (s4, "Find the frame", ["A known pattern marks the start.", "Then come the length, the message", "and a checksum."]),
        (s5, "The message", ["The same page also reads signals", "that change their strength (OOK,", "ASK) and Morse."]),
    ])


def main():
    for f in (overview, iq, modulation, noise_states, tuning, spectrum_view, am, nfm, wfm, rds, ssb, cw, dab, wifi_ofdm, wifi_b, ble,
              ble_connections, bt_classic, logitech, catv, lab):
        f()
    print(f"{len(list(OUT.glob('*.svg')))} diagrams, {sum(p.stat().st_size for p in OUT.glob('*.svg')) // 1024} KB in {OUT}")


if __name__ == "__main__":
    main()
