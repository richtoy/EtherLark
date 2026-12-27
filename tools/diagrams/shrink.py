"""Reduces the rendered diagrams to 256 colours. Run after render.js."""
from pathlib import Path

from PIL import Image

for f in sorted((Path(__file__).resolve().parents[2] / "docs/assets/how").glob("*.png")):
    picture = Image.open(f).convert("RGBA")
    picture.quantize(256, method=Image.Quantize.FASTOCTREE, dither=Image.Dither.NONE).save(f)
