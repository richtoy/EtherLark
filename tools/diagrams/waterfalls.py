#!/usr/bin/env python3
"""Draws the waterfall pictures of docs/how-demodulators-work.md: what each mode looks like in the app.

    pip install numpy pillow
    python3 tools/diagrams/waterfalls.py      (writes tools/diagrams/svg/wf-*.svg)

Then render.js and shrink.py, as for the diagrams (see diagrams.py).

Each picture is a real waterfall of a simulated signal. The signals are modulated as the standards
say, at their true width and speed, noise is added, and an FFT makes each line, as in the app:
the newest line is at the top, and the colours are those of the app's default colour map. Between
two lines the app skips samples, so short packets show up in some lines only. So do they here.
"""
import base64
import io

import numpy as np
from PIL import Image

from diagrams import BG, CYAN, LINE, SOFT, TEXT, W, document, line, rect, text

COLS, ROWS = 408, 90       # size of a waterfall in FFT values and lines
IW, IH = 612, 180          # its size in the picture
rng = np.random.default_rng(11)


# ---------------------------------------------------------------- from samples to the picture

def colours():
    """The default colour map (createGqrxMap in ColorMaps.kt)."""
    i = np.arange(256.0)
    stops = [0, 20, 70, 100, 150, 250, 255]
    rgb = [(0, 0, 0), (0, 0, 0), (0, 0, 140), (60, 125, 255), (255, 255, 0), (255, 0, 0), (255, 255, 255)]
    return np.stack([np.interp(i, stops, [c[k] for c in rgb]) for k in range(3)], 1).astype(np.uint8)


def cnoise(n):
    """Complex noise with power 1."""
    return (rng.normal(size=n) + 1j * rng.normal(size=n)) * np.sqrt(0.5)


def waterfall(pieces, fs, span, top=55.0, average=0.0):
    """One line per piece of samples, `span` Hz wide around the middle. The noise in the pieces has
    power 1; `top` is the level in dB above it, in one FFT value, that reaches red. `average` is the
    share of the line before that stays, as with the app's averaging: short signals fade out."""
    n = len(pieces[0])
    size = max(n, int(2 * COLS * fs / span))                   # short pieces are padded with zeros
    w = np.blackman(n)
    f = np.fft.fftshift(np.fft.fftfreq(size, 1 / fs))
    col = np.floor((f / span + 0.5) * COLS).astype(int)
    ok = (col >= 0) & (col < COLS)

    def level(x):
        p = np.abs(np.fft.fftshift(np.fft.fft(x * w, size))) ** 2 / np.sum(w ** 2)
        # several FFT values can share a column: the strongest is shown, so thin lines stay visible
        r = np.zeros(COLS)
        np.maximum.at(r, col[ok], p[ok])
        return 10 * np.log10(r + 1e-9)
    floor = np.median([level(cnoise(n)) for _ in range(8)])
    db = np.array([level(x) for x in pieces])
    for i in range(1, len(db)):
        db[i] = average * db[i - 1] + (1 - average) * db[i]
    index = np.clip(72 + (db - floor) * 150 / top, 0, 249).astype(np.uint8)
    return colours()[index][::-1]


def cut(x, n):
    """ROWS pieces of n samples, evenly spread over a continuous signal."""
    return [x[s:s + n] for s in np.linspace(0, len(x) - n, ROWS).astype(int)]


def picture(name, title, duration, image, ticks, marks, desc):
    """`ticks` are (position from 0 to 1, text). `marks` point at parts of the signal, either at one
    position or at a range: (position, text) or (from, to, text)."""
    png = io.BytesIO()
    Image.fromarray(image).save(png, "PNG")
    data = base64.b64encode(png.getvalue()).decode()
    x0, y0 = 14, 88
    b = [text(24, 36, title, 22, TEXT, 700), text(W - 24, 36, duration, 16, SOFT, anchor="end")]
    for *at, s in marks:
        px = [x0 + x * IW for x in at]
        b.append(text(sum(px) / len(px), 67, s, 16, CYAN, anchor="middle"))
        b += [line(x, 74, x, y0 - 2, CYAN, 2) for x in px]
        if len(px) == 2:
            b.append(line(px[0], 75, px[1], 75, CYAN, 2))
    b.append(f'<image x="{x0}" y="{y0}" width="{IW}" height="{IH}" preserveAspectRatio="none" '
             f'style="image-rendering:pixelated" href="data:image/png;base64,{data}"/>')
    b.append(rect(x0, y0, IW, IH, "none", 0, LINE, 1))
    for x, s in ticks:
        px = x0 + x * IW
        b += [line(px, y0 + IH, px, y0 + IH + 6, SOFT, 1.5), text(px, y0 + IH + 24, s, 15, SOFT, anchor="middle")]
    document(f"wf-{name}", W, y0 + IH + 38, title, desc, b)


# ---------------------------------------------------------------- building blocks

def low_pass(x, fs, edge):
    f = np.abs(np.fft.fftfreq(len(x), 1 / fs))
    y = np.fft.ifft(np.fft.fft(x) / (1 + (f / edge) ** 16))
    return y if np.iscomplexobj(x) else y.real


def voice(n, fs, seed):
    """A made-up voice: syllables with a gliding pitch, overtones and pauses. Peak 1."""
    r = np.random.default_rng(seed)
    t = np.arange(n) / fs
    at = np.arange(0, n / fs + 0.2, 0.17)                      # a syllable every 0.17 s
    loud = r.uniform(0.35, 1, len(at)) * (np.arange(len(at)) % 13 < 9)      # a pause after nine
    pitch = np.interp(t, at, 125 + 28 * np.sin(at * 2.1) + r.uniform(-14, 14, len(at)))
    phase = 2 * np.pi * np.cumsum(pitch) / fs
    env = np.interp(t, at, loud) * (0.55 + 0.45 * np.cos(2 * np.pi * (t / 0.17)))
    formants = [np.interp(t, at, r.uniform(lo, hi, len(at))) for lo, hi in ((300, 750), (900, 2200), (2400, 3000))]
    y = np.zeros(n)
    for k in range(1, 28):
        f = k * pitch
        a = sum(g * np.exp(-((f - c) / w) ** 2) for c, w, g in zip(formants, (180, 260, 350), (1, 0.5, 0.25)))
        y += (a + 0.02) * np.sin(k * phase)
    y *= env
    return y / np.abs(y).max()


def fm(message, fs):
    """Frequency modulation; `message` in Hz."""
    return np.exp(2j * np.pi * np.cumsum(message) / fs)


def gfsk(bits, sps, deviation, fs):
    """Bits as Bluetooth sends them: up for 1, down for 0, with soft edges."""
    f = np.repeat(np.where(bits, 1.0, -1.0), sps)
    k = np.exp(-0.5 * (np.arange(-sps, sps + 1) / (0.37 * sps)) ** 2)
    return fm(deviation * np.convolve(f, k / k.sum(), "same"), fs)


def ofdm(symbols, size, guard, carriers):
    """Many carriers side by side, each with four phases; power 1."""
    k = np.r_[-carriers // 2:0, 1:carriers // 2 + 1]
    x = np.zeros((symbols, size), complex)
    x[:, k] = np.exp(1j * (np.pi / 4 + np.pi / 2 * rng.integers(0, 4, (symbols, len(k)))))
    y = np.fft.ifft(x, axis=1) * size / np.sqrt(len(k))
    return np.hstack([y[:, -guard:], y]).ravel()


FS = 20_000_000            # the HackRF in the Wi-Fi, Bluetooth and cable modes
NFFT = 16384               # 0.8 ms at that rate


def shift(x, f, fs=FS):
    return x * np.exp(2j * np.pi * f * np.arange(len(x)) / fs)


def quiet():
    """A line without a signal: noise, and the receiver's own spike in the middle."""
    return cnoise(NFFT) + 0.12


def put(piece, packet, start, db):
    """Adds a packet that begins at sample `start`, which may lie outside the piece."""
    a, b = max(start, 0), min(start + len(packet), len(piece))
    if a < b:
        piece[a:b] += packet[a - start:b - start] * 10 ** (db / 20)


# ---------------------------------------------------------------- the modes

def am():
    fs, n = 24000, 9 * 24000
    x = (1 + 0.85 * voice(n, fs, 3)) * 10 + cnoise(n)
    picture("am", "AM", "9 seconds", waterfall(cut(x, 2048), fs, 20000, 48),
            ((0.05, "-9 kHz"), (0.275, "-4.5"), (0.5, "0"), (0.725, "+4.5"), (0.95, "+9 kHz")),
            ((0.5, "carrier"), (0.4, "voice"), (0.6, "voice")),
            "A steady vertical line, the carrier, with the voice as a mirror image on both sides.")


def nfm():
    fs, n = 48000, 9 * 48000
    t = np.arange(n) / fs
    on = ((t > 0.7) & (t < 4.6)) | (t > 5.8)
    x = fm(2600 * low_pass(voice(n, fs, 8), fs, 3000), fs) * on * 6 + cnoise(n)
    picture("nfm", "Narrow FM", "9 seconds", waterfall(cut(x, 2048), fs, 30000, 48),
            ((0.167, "-10 kHz"), (0.333, "-5"), (0.5, "0"), (0.667, "+5"), (0.833, "+10 kHz")),
            ((0.292, 0.708, "one radio channel, 12.5 kHz"),),
            "A band a few kilohertz wide that shrinks to a line when nobody speaks and is gone between transmissions.")


def stereo(t, fs, loud, seed):
    """The multiplex signal of an FM station in Hz of deviation: L+R, pilot, L-R and RDS."""
    r = np.random.default_rng(seed)
    n = len(t)

    def music():
        x = np.fft.rfft(r.normal(size=n))
        f = np.fft.rfftfreq(n, 1 / fs)
        y = np.fft.irfft(x / (1 + (f / 900) ** 1.2) / (1 + (f / 15000) ** 40) * (f > 40), n)
        return y / y.std()
    beat = np.interp(t, np.arange(0, 12, 0.09), r.uniform(0.15, 1.0, len(np.arange(0, 12, 0.09)))) * loud
    bits = np.cumsum(r.integers(0, 2, int(n / fs * 1187.5) + 2)) % 2 * 2.0 - 1       # differential
    at = t * 1187.5
    biphase = bits[at.astype(int)] * np.where(at % 1 < 0.5, 1, -1)
    rds = low_pass(biphase, fs, 2400) * np.cos(2 * np.pi * 57000 * t)
    sound = beat * (34000 * music() + 12000 * music() * np.sin(2 * np.pi * 38000 * t))
    return np.clip(sound, -66000, 66000) \
        + 6750 * np.sin(2 * np.pi * 19000 * t) + 2600 * rds


def wfm():
    fs, n = 480000, 9 * 480000
    t = np.arange(n) / fs
    x = fm(stereo(t, fs, 1.0, 5), fs) * 12 + cnoise(n)
    picture("wfm", "Wide FM", "9 seconds", waterfall(cut(x, 8192), fs, 400000, 60),
            ((0.0625, "-175 kHz"), (0.25, "-100"), (0.5, "0"), (0.75, "+100"), (0.9375, "+175 kHz")),
            ((0.25, 0.75, "one station, about 200 kHz"),),
            "A broad band that gets wider and narrower with the music, up to about 200 kilohertz.")


def rds():
    fs, n = 480000, 9 * 480000
    t = np.arange(n) / fs
    loud = np.interp(t, [0, 2.6, 2.9, 6.4, 6.5, 9], [1, 1, 0, 0, 1, 1])
    x = fm(stereo(t, fs, loud, 6), fs) * 60 + cnoise(n)
    picture("rds", "Wide FM in a pause", "9 seconds", waterfall(cut(x, 8192), fs, 200000, 84),
            ((0.215, "-57 kHz"), (0.405, "-19"), (0.5, "0"), (0.595, "+19"), (0.785, "+57 kHz")),
            ((0.215, "RDS"), (0.405, "pilot"), (0.595, "pilot"), (0.785, "RDS")),
            "While the music pauses, thin lines remain: the carrier, the pilot tone at 19 and RDS at 57 kilohertz on both sides.")


def ssb():
    fs, n = 24000, 9 * 24000
    f = np.fft.fftfreq(n, 1 / fs)
    x = np.fft.ifft(np.fft.fft(voice(n, fs, 21)) * ((f > 200) & (f < 2900))) * 45 + cnoise(n)
    picture("ssb", "Single sideband (USB)", "9 seconds", waterfall(cut(x, 2048), fs, 10000, 58),
            ((0.1, "-4 kHz"), (0.3, "-2"), (0.5, "0"), (0.7, "+2"), (0.9, "+4 kHz")),
            ((0.5, "tuned here"), (0.67, "voice")),
            "Ragged stripes on one side of the tuned frequency only, without a carrier, and nothing in the pauses.")


MORSE = dict(zip("ACDEGKNOQRT", (".-", "-.-.", "-..", ".", "--.", "-.-", "-.", "---", "--.-", ".-.", "-")))


def keying(message, dot, t, start):
    """1 while the key is down. A dash is three dots long, so is the gap between two letters."""
    units = []
    for ch in message:
        if ch == " ":
            units += [0] * 4
            continue
        for s in MORSE[ch]:
            units += [1] * (1 if s == "." else 3) + [0]
        units += [0, 0]
    k = np.floor((t - start) / dot).astype(int)
    return np.where((k >= 0) & (k < len(units)), np.array(units)[np.clip(k, 0, len(units) - 1)], 0).astype(float)


def cw():
    fs, n = 4000, int(3.3 * 4000)
    t = np.arange(n) / fs
    x = cnoise(n)
    for f, dot, message, start, a in ((0, 0.085, "CQ DE", 0.12, 4.5), (-420, 0.06, "RKN GOT DE AN TEN", -0.4, 1.7),
                                     (560, 0.11, "NO QRT AR", -0.8, 1.1)):
        key = keying(message, dot, t, start)
        x += a * np.convolve(key, np.hanning(22) / np.hanning(22).sum(), "same") * np.exp(2j * np.pi * f * t)
    picture("cw", "Morse code", "3 seconds", waterfall(cut(x, 200), fs, 1700, 34),
            ((0.5 - 600 / 1700, "-600 Hz"), (0.5, "0"), (0.5 + 600 / 1700, "+600 Hz")),
            ((0.5 - 420 / 1700, "a second station"), (0.5, "C Q"), (0.5 + 560 / 1700, "a third")),
            "Thin vertical lines cut into short and long pieces, the dots and dashes. Three stations fit side by side.")


def dab():
    fs = 2_048_000
    pieces = []
    f = np.fft.fftfreq(4096, 1 / fs)
    for i in range(ROWS):
        frame = np.concatenate([np.zeros(2656), ofdm(76, 2048, 504, 1536)])     # 96 ms, begins with a pause
        s = rng.integers(0, len(frame) - 4096)
        x = np.fft.fft(frame[s:s + 4096])
        # an echo 3 microseconds late, whose phase drifts slowly
        x *= 1 + 0.45 * np.exp(-2j * np.pi * (f * 3e-6 + 0.1 + i / 260))
        pieces.append(np.fft.ifft(x) * 9 + cnoise(4096))
    picture("dab", "DAB+", "5 seconds", waterfall(pieces, fs, fs, 38),
            ((0.125, "-768 kHz"), (0.5, "0"), (0.875, "+768 kHz")), ((0.125, 0.875, "one ensemble, a dozen stations"),),
            "A solid block 1.5 megahertz wide with sharp edges that never changes. An echo makes part of it a little weaker.")


BARKER = np.array([1, -1, 1, 1, -1, 1, 1, 1, -1, -1, -1.0])


def wifi():
    old = []
    for _ in range(3):
        chips = np.concatenate([b * BARKER for b in rng.choice([-1, 1], 2300)])
        x = chips[(np.arange(46000) * 11 / 20).astype(int) % len(chips)] + 0j
        old.append(low_pass(x, FS, 9.5e6))
    pieces = []
    for i in range(ROWS):
        x = quiet()
        if i % 11 == 4 or i % 17 == 9:                          # announcements, 2.3 ms long
            put(x, old[i % 3], -int(rng.integers(0, 20000)), 14 if i % 11 == 4 else 6)
        elif rng.random() < (0.85 if 30 < i < 48 or 66 < i < 76 else 0.22):     # data comes in bursts
            put(x, ofdm(int(rng.integers(20, 200)), 64, 16, 52), int(rng.integers(-3000, 12000)), rng.choice([9, 18]))
        pieces.append(x)
    picture("wifi", "Wi-Fi", "2 seconds", waterfall(pieces, FS, FS, 34),
            ((0.1, "2429"), (0.5, "2437 MHz"), (0.9, "2445")), ((0.09, 0.91, "one channel"),),
            "Horizontal bars across the whole channel, each a packet, with gaps between them. The new format has a flat top, "
            "the old one is strongest in the middle.")


def ble():
    pieces = []
    for i in range(ROWS):
        x = quiet()
        # a dozen devices, each about ten times a second, 0.2 to 0.4 ms at a time
        for _ in range(rng.poisson(120 * (0.82e-3 + 0.3e-3))):
            p = gfsk(rng.integers(0, 2, int(rng.integers(180, 380))), 20, 250e3, FS)
            put(x, shift(p, 5e6), int(rng.integers(-3000, 14000)), rng.uniform(4, 24))
        pieces.append(x)
    picture("ble", "Bluetooth Low Energy", "2 seconds", waterfall(pieces, FS, FS, 32, 0.45),
            ((0.25, "2392"), (0.5, "2397 MHz"), (0.75, "2402")),
            ((0.5, "own spike"), (0.75, "channel 37")),
            "Short dashes, all at the same frequency, at irregular times. The thin line in the middle comes from the receiver.")


def ble_connections():
    pieces = []
    links = [(rng.uniform(10, 24), rng.integers(1, 3)) for _ in range(4)]
    for i in range(ROWS):
        x = quiet()
        for db, speed in links:
            # a meeting every 7.5 ms on one of 37 channels: question and answer, 0.15 ms apart
            start = int(rng.integers(-6000, int(7.5e-3 * FS) - 6000))
            ch = int(rng.integers(0, 37))
            if ch < 10:
                for k in range(2):
                    p = gfsk(rng.integers(0, 2, 100 * speed), 20 // speed, 250e3 * speed, FS)
                    put(x, shift(p, (ch - 4.5) * 2e6), start + k * 5000, db - 5 * k)
        pieces.append(x)
    picture("ble-connections", "Bluetooth connections", "2 seconds", waterfall(pieces, FS, FS, 30, 0.45),
            ((0.05, "2424"), (0.5, "2433 MHz"), (0.95, "2442")), ((0.03, 0.97, "ten of the 37 channels"),),
            "Short dashes scattered over the whole width, each time on another channel.")


def bt_classic():
    pieces = []
    for i in range(ROWS):
        x = quiet()
        # music: a packet of 2.9 ms and a short answer in every 3.75 ms, each on a new channel
        start = int(rng.integers(-75000, 0))
        for _ in range(2):
            for off, bits, db in ((0, 2870, 22), (62500, 126, 15)):
                ch = int(rng.integers(0, 79))
                if ch < 19:
                    put(x, shift(gfsk(rng.integers(0, 2, bits), 20, 160e3, FS), (ch - 9) * 1e6), start + off, db)
            start += 75000
        pieces.append(x)
    picture("bt-classic", "Classic Bluetooth", "2 seconds", waterfall(pieces, FS, FS, 34, 0.45),
            ((0.05, "2402"), (0.5, "2411 MHz"), (0.95, "2420")), ((0.03, 0.97, "19 of the 79 channels"),),
            "Many dashes 1 megahertz wide, scattered like confetti over the whole width.")


def logitech():
    pieces = []
    for i in range(ROWS):
        x = quiet()
        if not 40 < i < 52:                                     # the mouse rests for a moment
            start = int(rng.integers(-3400, int(8e-3 * FS) - 3400))
            packet = np.concatenate([np.ones(960), gfsk(rng.integers(0, 2, 180), 10, 500e3, FS)])
            for k, db in ((0, 24), (6500, 17)):                 # the mouse, then its receiver
                put(x, shift(packet, 3e6), start + k, db)
        pieces.append(x)
    picture("logitech", "Logitech Unifying", "2 seconds", waterfall(pieces, FS, FS, 32, 0.45),
            ((0.05, "-9 MHz"), (0.5, "0"), (0.95, "+9 MHz")), ((0.65, "a mouse"),),
            "Short dashes 2 megahertz wide, one below the other on a single channel, only while the mouse moves.")


def catv():
    f = np.fft.fftfreq(NFFT, 1 / FS)
    pieces = []
    for _ in range(ROWS):
        x = cnoise(NFFT) + 0.12
        for c, db in ((-8e6, 24), (0, 26), (8e6, 23)):
            # 6.9 million symbols a second with a roll-off of 15 %
            d = (np.abs(f - c) / 3.45e6 - 0.85) / 0.3
            shape = np.where(d < 0, 1.0, np.where(d > 1, 0.0, np.cos(np.pi / 2 * np.clip(d, 0, 1))))
            x += np.fft.ifft(np.fft.fft(cnoise(NFFT)) * shape) * 10 ** (db / 20) * (1 + 0j)
        pieces.append(x)
    picture("catv", "Cable TV", "2 seconds", waterfall(pieces, FS, FS, 44),
            ((0.1, "-8 MHz"), (0.5, "0"), (0.9, "+8 MHz")), ((0.3, 0.7, "one channel, 8 MHz"), (0.1, "the next"), (0.9, "the next")),
            "Solid blocks side by side that never change, with narrow dark gaps between them.")


def lab():
    fs, n = 96000, int(5.4 * 96000)
    t = np.arange(n) / fs
    bits = rng.integers(0, 2, 700)
    f = np.where(bits[(t * 100).astype(int)], 5000.0, -5000.0)
    on = (t + 0.7) % 2.3 < 1.3
    x = fm(f, fs) * on * 6 + cnoise(n)
    picture("lab", "Test signal (2-FSK)", "5 seconds", waterfall(cut(x, 2400), fs, 40000, 48),
            ((0.125, "-15 kHz"), (0.375, "-5"), (0.5, "0"), (0.625, "+5"), (0.875, "+15 kHz")), ((0.375, "0"), (0.625, "1")),
            "Two parallel lines, one for 0 and one for 1, that come and go together with each transmission.")


def main():
    global rng
    rng = np.random.default_rng(11)
    for draw in (am, nfm, wfm, rds, ssb, cw, dab, wifi, ble, ble_connections, bt_classic, logitech, catv, lab):
        draw()


if __name__ == "__main__":
    main()
