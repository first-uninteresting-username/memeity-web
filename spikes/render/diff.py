"""Compare the resvg render with a browser screenshot of the same SVG.

Usage: python3 -I diff.py render.png browser.png diff.png
Prints the share of pixels differing by more than a few levels, per region.
"""
import sys
from PIL import Image, ImageChops

a = Image.open(sys.argv[1]).convert("RGB")
b = Image.open(sys.argv[2]).convert("RGB").crop((0, 0, *a.size))
d = ImageChops.difference(a, b).convert("L")
d.point(lambda v: 255 if v > 24 else 0).save(sys.argv[3])


def share(box, thr=24):
    hist = d.crop(box).histogram()
    return sum(hist[thr + 1 :]) / sum(hist)


w, h = a.size
print(f"whole canvas: {share((0, 0, w, h)):.2%} of pixels differ by >24/255")
for name, box in {
    "image layer": (90, 0, 990, 880),
    "caption text": (0, 900, 860, 1200),
    "shape": (740, 20, 1040, 200),
    "raw svg": (860, 980, 1040, 1160),
}.items():
    print(f"  {name:13} {share(box):.2%}")
