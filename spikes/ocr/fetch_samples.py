"""Download the sample memes listed in truth.json into samples/.

Usage: python3 -I fetch_samples.py truth.json samples

The set was picked on 2026-12-08: the first two still images (jpg/png) with at least four
mostly-alphabetic caption words from the past year's top captions of ten popular imgflip
templates. The ground truth is the caption text imgflip puts in each image's alt text.
"""
import json, pathlib, sys, urllib.request

truth, out = json.load(open(sys.argv[1])), pathlib.Path(sys.argv[2])
out.mkdir(exist_ok=True)
for t in truth:
    req = urllib.request.Request(t["url"], headers={"User-Agent": "Mozilla/5.0"})
    (out / t["file"]).write_bytes(urllib.request.urlopen(req).read())
print(f"{len(truth)} samples in {out}")
