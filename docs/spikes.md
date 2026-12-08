# M0 spikes

Results of the spikes in [PLAN.md §8](../PLAN.md#8-milestones).

## OCR: ocrs vs. PaddleOCR — decision: **PaddleOCR (PP-OCRv6 small via `oar-ocr`)**

Run 2026-12-08. Reproduce with `nix develop .#spike -c spikes/ocr/run.sh`.

### Setup

- **Samples**: 20 English memes from imgflip, the top captions of the past year for ten popular
  templates (Drake, Distracted Boyfriend, Expanding Brain, UNO Draw 25, Two Buttons, …), two
  per template. The ground truth is the caption text imgflip stores in each image's alt text.
  URLs and captions: [`spikes/ocr/truth.json`](../spikes/ocr/truth.json). The images are not
  committed. [`fetch_samples.py`](../spikes/ocr/fetch_samples.py) downloads them.
- **Engines**, each built alone into a release binary, models loaded once, images processed
  one after another ([`src/main.rs`](../spikes/ocr/src/main.rs)):
  - `ocrs` 0.14 (pure Rust, `rten`), default models.
  - PaddleOCR PP-OCRv6 small det+rec through `oar-ocr` 0.10 (ONNX Runtime via `ort`,
    linked statically), with the same models, detection settings and 0.5 confidence cut-off
    as upstream memeity's `src-tauri/src/ocr/paddle.rs`.
- **Hardware**: 2-core aarch64 (Neoverse-N1), runs with 1 and 2 threads. `ocrs` needs
  `RTEN_NUM_THREADS` to limit threads, not `RAYON_NUM_THREADS`.
- **Metrics** ([`score.py`](../spikes/ocr/score.py)): *word recall* is the share of caption
  words found in the OCR text. *Search recall* counts only words of 4+ letters. *Substring
  recall* also counts a word glued to its neighbours, as FTS5's `trigram` tokenizer would
  match it. Extra text such as the template's own labels or watermarks is not penalised.

### Results

| | ocrs | PaddleOCR v6 small |
|---|---|---|
| Word recall | 87 % | **96 %** |
| Search recall (4+ letters) | 85 % | **97 %** |
| Substring search recall | 94 % | **100 %** |
| Per image, 1 thread (median / max) | 0.88 s / 1.5 s | 0.89 s / 1.7 s |
| Per image, 2 threads (median / max) | 0.47 s / 0.8 s | 0.51 s / 0.9 s |
| Model load | 8 ms | ~100 ms |
| Peak RSS, 1 thread | **165 MiB** | 289 MiB |
| Peak RSS, 2 threads | 215 MiB | 296 MiB |
| Stripped binary (spike only) | **4.8 MiB** | 27.3 MiB |
| Model files | **12 MiB** | 30 MiB |

How each engine fails:

- **ocrs** often drops the spaces between words in Impact-style captions ("Peoplewith",
  "DONOTHING", "ANDIAUGH"). With a word tokenizer those words become unsearchable. Substring
  search recovers most of them, but some are also misread.
- **PaddleOCR** misses a few short words and a little white text on a dark panel
  ("Using white text"); ocrs misses that panel too. It gets the most important words right
  on every sample.

### Decision

Use **PaddleOCR PP-OCRv6 small via `oar-ocr`**, as upstream does. Both engines run equally
fast. Paddle finds clearly more of the caption text, and finding memes by their text is the
point of OCR. It costs about 23 MiB of binary, about 18 MiB of models and about 100 MiB more
peak RAM while OCR runs. All of that fits the budget: OCR runs once per image, and 1k memes
take about 15 minutes on one core.

Consequences for the build:

- `ort-sys` downloads a prebuilt ONNX Runtime **at build time** (needs OpenSSL in the build
  environment) and links it statically. The Docker build stage therefore needs network access;
  the runtime image does not. Prebuilt binaries exist for x86_64 and aarch64 Linux.
- Bake the three model files into the image and verify them against
  [`spikes/ocr/models.sha256`](../spikes/ocr/models.sha256).
- Load the engine when the OCR queue has work and drop it once the queue is empty (loading
  takes about 100 ms), so the ~290 MiB are only held while OCR runs.
- Use 1 OCR thread by default so OCR doesn't starve request handling on a small instance.

Caveats: 20 clean, imgflip-rendered captions are easier than screenshots or photos of text,
so absolute numbers will be lower on a real library. The comparison between the two engines
is what matters here.

Side finding for M2: FTS5's `trigram` tokenizer would make search tolerant of OCR word-gluing
and allow partial-word queries. Worth weighing against the default `unicode61` tokenizer
when the search schema is designed.

## resvg rendering

Not done yet.

## Docker image size

Not done yet.
