#!/usr/bin/env bash
# M0 OCR spike. Run from the repo root inside `nix develop .#spike`:
#   spikes/ocr/run.sh
# Fetches samples + models if missing, builds each engine alone, and runs it with 1 and 2
# threads under `time -v` (peak RSS). Results land in spikes/ocr/results/.
set -euo pipefail
cd "$(dirname "$0")"

[ -d samples ] || python3 -I fetch_samples.py truth.json samples
mkdir -p models results
cd models
for f in pp-ocrv6_small_det.onnx pp-ocrv6_small_rec.onnx ppocrv6_dict.txt; do
  [ -f "$f" ] || curl -sSLO "https://github.com/GreatV/oar-ocr/releases/download/v0.7.0/$f"
done
for f in text-detection.onnx text-recognition.onnx; do
  [ -f "$f" ] || curl -sSLO "https://ocrs-models.s3-accelerate.amazonaws.com/$f"
done
sha256sum -c ../models.sha256
cd ..

for engine in ocrs paddle; do
  cargo build -q --release --no-default-features --features "$engine" --target-dir "target/$engine"
  bin="target/$engine/release/ocr-spike"
  echo "$engine binary: $(stat -c %s "$bin") bytes"
  for threads in 1 2; do
    out="results/$engine-t$threads"
    RTEN_NUM_THREADS=$threads RAYON_NUM_THREADS=$threads command time -v "$bin" "$engine" models samples "$threads" \
      >"$out.jsonl" 2>"$out.time"
    echo "$engine t$threads peak RSS: $(grep 'Maximum resident' "$out.time" | awk '{print $NF}') KiB"
  done
done
python3 -I score.py truth.json results/*.jsonl
