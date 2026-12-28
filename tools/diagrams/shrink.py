"""Reduces the rendered diagrams to 256 colours. Run after render.js.

Each PNG also gets the checksum of the SVG it was made from, so that check.py notices a forgotten
rendering. (Comparing the pictures themselves would not work: fonts differ between computers.)
"""
import hashlib
from pathlib import Path

from PIL import Image, PngImagePlugin

HERE = Path(__file__).resolve().parent


def checksum(svg):
    return hashlib.sha256(svg.read_text(encoding="utf-8").encode()).hexdigest()


if __name__ == "__main__":
    for svg in sorted((HERE / "svg").glob("*.svg")):
        f = HERE.parents[1] / "docs/assets/how" / f"{svg.stem}.png"
        info = PngImagePlugin.PngInfo()
        info.add_text("Source-SHA256", checksum(svg))
        picture = Image.open(f).convert("RGBA")
        picture.quantize(256, method=Image.Quantize.FASTOCTREE, dither=Image.Dither.NONE).save(f, pnginfo=info)
