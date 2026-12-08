#!/usr/bin/env bash
# M0 render spike. Run from the repo root inside `nix develop .#spike`:
#   spikes/render/run.sh [base image]
# Renders a document with every layer type to out/render.png and writes out/doc.svg.
# For the browser comparison, open out/doc.svg in Chrome (served over http, next to
# Anton-Regular.ttf), screenshot it at 1080x1200 to out/browser.png, then run diff.py.
set -euo pipefail
cd "$(dirname "$0")"
base="${1:-../ocr/samples/drake-hotline-bling-1.jpg}"
mkdir -p out
cp ../../assets/fonts/Anton-Regular.ttf out/
cargo build -q --release
command time -f "peak RSS %M KiB, wall %e s" target/release/render-spike out/Anton-Regular.ttf "$base" out
if [ -f out/browser.png ]; then python3 -I diff.py out/render.png out/browser.png out/diff.png; fi
