#!/usr/bin/env bash
# Downloads the OCR models (PaddleOCR PP-OCRv6 small, docs/spikes.md) into ./models, or the
# folder given as the first argument, and checks them against scripts/models.sha256.
# The server finds them through MEMEITY_MODELS (default ./models). The Dockerfile fetches
# the same files with the same checksums.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
dir="${1:-models}"
mkdir -p "$dir"
cd "$dir"
base=https://github.com/GreatV/oar-ocr/releases/download/v0.7.0
while read -r _ f; do
  [ -f "$f" ] || curl -fsSLO "$base/$f"
done <"$here/models.sha256"
sha256sum -c --quiet "$here/models.sha256"
echo "OCR models ready in $(pwd)"
