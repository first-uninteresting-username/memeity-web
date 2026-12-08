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

## resvg rendering — works; preview matches export

Run 2026-12-08 with resvg 0.51 and the bundled font
[Anton](../assets/fonts/) (SIL OFL 1.1). Reproduce with
`nix develop .#spike -c spikes/render/run.sh`.

[`spikes/render/src/main.rs`](../spikes/render/src/main.rs) compiles one 1080×1200 document
by hand into the SVG the editor will emit. It has one layer of each type:

| Layer | SVG | Result |
|---|---|---|
| image | `<image href="data:…">` scaled into its box | ✅ |
| text | `<text>` + one `<tspan>` per line, `paint-order="stroke"` for the outline, `text-anchor="middle"` | ✅ outline under the fill, centered |
| shape | `<rect>` in a `<g>` with translate + rotate around its center + opacity | ✅ |
| drawing | strokes inside a `<g mask>`, where the mask is a white rect with black eraser strokes | ✅ the eraser cuts the drawing only; the image below stays intact |
| raw SVG | nested `<svg viewBox>` placed by the common transform | ✅ |

**Performance** (1 core, Neoverse-N1): font load 1 ms, text wrapping 1–5 ms, parse 1 ms,
**render 70 ms**, PNG encode 170 ms, lossless WebP encode 13 ms. **Peak RSS 20 MiB.** The
spike binary is 4.1 MiB. Output: PNG 565 KiB, lossless WebP 505 KiB.

**Browser vs. resvg**: headless Chrome 156 rendered the same `doc.svg` at 1080×1200, with the
font loaded through `@font-face` in an SVG `<style>`; usvg ignores that rule and takes fonts
from its own resolver. 0.88 % of pixels differ by more than 24/255. The image layer differs on
0.01 % and the caption box on 4 %. Every difference is a one-pixel anti-aliasing fringe on
glyph and stroke edges, with identical line breaks and positions
([`diff.py`](../spikes/render/diff.py)). The preview matches the export.

### Findings for M4

- **The server wraps text.** SVG has no automatic line wrapping, so the compiler breaks lines
  into `box_width` itself and emits one `<tspan>` per line. Measuring with usvg (parse a
  one-line `<text>`, read its bounding box) uses exactly the shaping resvg renders with. It
  takes about 1 ms per measurement, so greedy wrapping of a caption costs a few ms. The browser
  never re-wraps; it shows the server's line breaks. While the user is typing, the editor
  needs a debounced `PATCH` to get new line breaks.
- **Image layers in the compiled SVG**: the browser preview should reference
  `/api/v1/memes/{id}/file` (the auth cookie applies), not base64. Inlining a 50 KiB meme
  produced a 65 KiB SVG. For rendering, use a usvg `ImageHrefResolver` that maps those URLs
  to files on disk. External URLs stay unresolved (usvg never fetches over the network).
- **Output format**: the `image` crate encodes WebP losslessly only. Lossless WebP is 10 %
  smaller than PNG and 13× faster to encode here, so it is a good default for saved edits.
  Lossy WebP would need libwebp (C).
- **Emoji**: Anton has no emoji, and captions do use them (one sample caption had "🤣🤣").
  Without a fallback font they render as nothing. See PLAN.md §9 F-EMOJI.
- API change in usvg 0.51: fonts come from a `FontResolver` passed in `usvg::Resolvers`
  (`FontdbResolver::new(|| db)`), not from `Options::fontdb`.

## Docker image size — 147 MB at M1; ~200 MB expected with OCR

Measured 2026-12-08 in CI (`docker image ls`, uncompressed): **147 MB** for the M1 image
(debian trixie-slim, the 7 MiB server binary, the SPA and the font). ONNX Runtime (~23 MiB)
and the OCR models (30 MiB) arrive with M3, so the full image should be about 200 MB.

Original estimate, before any build:

There is no container runtime on the dev host, so the real image is built by Orchard during
M1. Estimate from the parts measured above:

| Part | Size |
|---|---|
| debian-slim base | ~75 MiB |
| server binary (Axum + resvg + statically linked ONNX Runtime) | ~35 MiB |
| OCR models (PP-OCRv6 small det + rec + dict) | 30 MiB |
| SPA build + font | ~2 MiB |
| **Total** | **~140 MiB** |

Peak RAM while OCR runs is about 290 MiB (OCR) plus about 20 MiB per concurrent render plus
the server itself, well inside the "well under 1 GB" target.
