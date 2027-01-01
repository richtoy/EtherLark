#!/usr/bin/env python3
"""Checks that the pictures of the documentation belong together:

    script -> SVG      drawing them again gives the committed SVG files
    SVG -> PNG         each PNG was rendered from the current SVG (see shrink.py)
    SVG -> page        the pages use each picture, with the SVG's description as alt text

    pip install numpy pillow
    python3 tools/diagrams/check.py           (fails if something is out of date)
    python3 tools/diagrams/check.py --fix     (writes the alt texts into the pages first)
"""
import base64
import io
import re
import sys
import tempfile
from html import unescape
from pathlib import Path

import numpy as np
from PIL import Image

import antennas
import diagrams
import waterfalls
from shrink import HERE, checksum

ROOT = HERE.parents[1]
SVG, PNG = HERE / "svg", ROOT / "docs/assets/how"
PAGES = [*sorted((ROOT / "docs").glob("*.md")), ROOT / "Readme.md"]
NUMBER = re.compile(r"-?\d+\.?\d*(?:e-?\d+)?")
IMAGE = re.compile(r'data:image/png;base64,([^"]+)')
LINK = re.compile(r"!\[([^\]]*)\]\((?:docs/)?assets/how/([\w-]+)\.png\)")


def same(a, b):
    """Equal apart from rounding, which can differ in the last digit between processors."""
    pictures = [[np.asarray(Image.open(io.BytesIO(base64.b64decode(p))).convert("RGB")).astype(int)
                 for p in IMAGE.findall(s)] for s in (a, b)]
    a, b = IMAGE.sub("", a), IMAGE.sub("", b)
    if NUMBER.sub("#", a) != NUMBER.sub("#", b) or [p.shape for p in pictures[0]] != [p.shape for p in pictures[1]]:
        return False
    numbers = [np.array(NUMBER.findall(s), float) for s in (a, b)]
    return bool(np.all(np.abs(numbers[0] - numbers[1]) < 0.11)
                and all(np.abs(p - q).max() <= 16 for p, q in zip(*pictures)))


def alt(svg):
    s = svg.read_text(encoding="utf-8")
    title, desc = (unescape(re.search(f"<{t}>(.*?)</{t}>", s)[1]) for t in ("title", "desc"))
    return f"{title}: {desc}".replace("[", "(").replace("]", ")")


def main():
    wrong, used = [], set()
    alts = {f.stem: alt(f) for f in SVG.glob("*.svg")}
    for page in PAGES:
        s = page.read_text(encoding="utf-8")
        if "--fix" in sys.argv:
            fixed = LINK.sub(lambda m: m[0].replace(f"![{m[1]}]", f"![{alts.get(m[2], m[1])}]", 1), s)
            if fixed != s:
                page.write_text(fixed, encoding="utf-8")
            s = fixed
        for m in LINK.finditer(s):
            used.add(m[2])
            if m[2] not in alts:
                wrong.append(f"{page.name}: there is no {m[2]}.svg")
            elif m[1] != alts[m[2]]:
                wrong.append(f"{page.name}: the alt text of {m[2]} is out of date, run check.py --fix")
    with tempfile.TemporaryDirectory() as d:
        diagrams.OUT = Path(d)
        diagrams.main()
        waterfalls.main()
        antennas.main()
        drawn = {f.stem: f.read_text(encoding="utf-8") for f in Path(d).glob("*.svg")}
    for name in sorted(drawn.keys() | alts.keys()):
        if name not in drawn:
            wrong.append(f"{name}.svg: no script draws it")
        elif name not in alts or not same(drawn[name], (SVG / f"{name}.svg").read_text(encoding="utf-8")):
            wrong.append(f"{name}.svg: out of date, run diagrams.py, waterfalls.py and antennas.py")
        elif not (PNG / f"{name}.png").exists() \
                or Image.open(PNG / f"{name}.png").info.get("Source-SHA256") != checksum(SVG / f"{name}.svg"):
            wrong.append(f"{name}.png: not rendered from the current SVG, run render.js and shrink.py")
        elif name not in used:
            wrong.append(f"{name}.png: no page shows it")
    print("\n".join(wrong) or f"{len(drawn)} pictures are up to date.")
    return 1 if wrong else 0


if __name__ == "__main__":
    sys.exit(main())
