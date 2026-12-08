# memeity-web — plan

Status: **draft, waiting on answers to [Open questions](#open-questions)**. Choices marked
_(default)_ are what we build if a question stays unanswered.

## 1. Goal

A self-hosted reimplementation of [memeity](https://memeity.stelle.codes/) ("a meme folder
for the modern era") as a web app. Memes live on **your own server**, not Google Drive.

Two parts:

- **Server** — owns everything: storage, metadata, OCR, search, tag suggestions, the layer
  editor's document model, and rendering. Exposes a documented HTTP API.
- **Web frontend** — one client of that API. It holds no logic the API does not also
  expose. Anyone can write another frontend for their instance, and agents can drive the
  whole app (including editing memes) through the API alone.

### Kept from memeity

| Feature | Notes for the web version |
|---|---|
| Meme library | Upload by file picker, drag-and-drop, and paste (`Ctrl+V` in the browser is a paste event, not a shortcut feature). |
| Filename + OCR search | OCR runs on the server, once per image, stored in the DB. |
| Smart (semantic) search | CLIP embeddings on the server, optional (see Q-SEARCH). |
| Tags | Color-coded, bulk tagging, `#tag` in the query. |
| Tag suggestions | Learned from your own tagging; auto-apply only with "proven" tags; reversible. |
| Import from link | X, Reddit, Bluesky, Imgur post URL → every image saved full size, named after the post. |
| Editor | Captions (Impact-style, Arial-style, Times-style + outline), freehand drawing, rect/ellipse/arrow, image stickers, move/resize/rotate, undo every step, eraser that only touches drawings. **New: layers and raw-SVG layers.** |
| Save as new meme | Original is never modified. |
| Copy | "Paste to app" becomes "copy image to clipboard" in the browser. |

### Dropped on purpose

- Keyboard shortcuts (global hotkey, `Ctrl+E`, `Ctrl+K`, `Shift+Enter`, …).
- Google Drive sync — files stay on the server.
- GIFs — no Tenor search, no GIF upload/playback. Uploads are still images only.

## 2. Framework evaluation

The server does the heavy work: OCR model inference, CLIP inference, SVG/raster
compositing, and an image store. The deciding factors are (a) the quality of the SVG
renderer, (b) ONNX/model inference, (c) packaging on NixOS, (d) an OpenAPI spec generated
from code so the docs cannot drift.

| Option | SVG rendering | OCR / CLIP | OpenAPI from code | Packaging | Verdict |
|---|---|---|---|---|---|
| **Rust — Axum** | `resvg` (reference-quality, no browser, pure Rust) | `ort` (ONNX Runtime) running PaddleOCR + CLIP ONNX models; upstream memeity already does PaddleOCR + CLIP in Rust (Tauri) | `utoipa` + Scalar/Swagger UI | One static-ish binary, trivial NixOS module | **Recommended** |
| Python — FastAPI | `resvg-py` / CairoSVG | Best ecosystem (PaddleOCR, RapidOCR, open_clip) | Built in, excellent | Heavy; PaddlePaddle/torch on Nix is painful; ~1–2 GB closure | Strong runner-up |
| TypeScript — Hono on Bun/Node | `@resvg/resvg-js` | `onnxruntime-node` | `@hono/zod-openapi` | Fine; native addons need care on Nix | Good if one language for both halves matters most |
| Go | No good native SVG renderer | Weak (cgo ONNX bindings) | `huma` | Excellent | Rejected: rendering + ML both weak |

**Recommendation _(default)_:** Rust + Axum + `utoipa` (OpenAPI 3.1) + SQLite (`sqlx`, FTS5)
+ `ort` (ONNX Runtime) + `resvg`/`tiny-skia` + `image`.
Why: the editor's whole document compiles to SVG (§5), so `resvg` is the core of the
product; Rust gives a lean single binary that fits a NixOS module; upstream memeity's
Rust OCR/CLIP code is a proven reference (GPL-3.0 — see Q-LICENSE).

**Frontend _(default)_:** SvelteKit in SPA mode (`adapter-static`), TypeScript, typed API
client generated from the server's OpenAPI spec (`openapi-typescript` + `openapi-fetch`).
Why: upstream memeity's UI is Svelte, so look and components can be ported; SPA output is
plain static files the server can serve itself. Alternative: React + Vite (bigger
ecosystem for canvas editors like Konva), not needed because the editor canvas is just
the server's SVG plus drag handles.

Library choices above are verified with a spike in M0 before committing (OCR crate vs.
hand-rolled ONNX pipeline, CLIP ONNX export, `resvg` font handling).

## 3. Architecture

```
            ┌────────────── server (single binary) ─────────────────────┐
browser ──▶ │ HTTP API (Axum) ── /api/v1/*  ── OpenAPI at /api/openapi.json │
agent   ──▶ │   │                                                        │
            │   ├─ library: memes, tags, import-from-link                │
            │   ├─ search: FTS5 (filename+OCR+tags) + vector (CLIP)      │
            │   ├─ jobs: OCR, embed, thumbnail, tag-suggest (worker pool)│
            │   ├─ editor: documents, layers, history (undo/redo)        │
            │   └─ render: document → SVG → PNG/WebP/JPEG via resvg      │
            │ static: serves the built SPA at /                          │
            └──────────────┬─────────────────────────────────────────────┘
                           │
              data dir: blobs/ (content-addressed by sha256), db.sqlite,
                        models/ (OCR ~30 MB, CLIP ~155 MB), fonts/
```

- **Storage:** originals stored once by sha256 (dedupe on upload); thumbnails derived and
  cacheable. SQLite holds metadata, OCR text, tags, embeddings, editor documents.
- **Jobs:** in-process queue persisted in SQLite so work survives restarts. Every meme has
  a visible processing state (`ocr: pending|done|failed`, `embedding: …`).
- **Vector search:** brute-force cosine over embeddings in memory _(default)_ — a personal
  library of tens of thousands of images fits easily; swap for `sqlite-vec` if needed.
- **Plain folder on disk?** See Q-STORAGE: optionally mirror memes as real files named by
  their title so the library is browsable without the app.

## 4. API

- REST + JSON under `/api/v1`. Binary up/downloads use `multipart/form-data` and image
  responses.
- **OpenAPI 3.1 generated from the code** (`utoipa`), served at `/api/openapi.json`, with
  an interactive reference at `/api/docs`. CI fails if the committed `docs/openapi.json`
  differs from the generated one, so the spec is reviewable in diffs.
- `docs/agents.md` (and `/llms.txt`) — a task-oriented guide for agents: "find a meme",
  "add a caption", "add an SVG layer", "render and save".
- Auth: bearer API tokens for agents and scripts, session cookie for the browser (see
  Q-AUTH).
- Errors: RFC 9457 problem+json. Lists: cursor pagination. Writes to editor documents use
  `If-Match` revision numbers (optimistic concurrency), so a human and an agent editing
  the same document cannot silently overwrite each other.

### Endpoint sketch

```
# library
POST   /memes                      upload (multipart, many files)
POST   /memes/import               {url} → X/Reddit/Bluesky/Imgur post images
GET    /memes                      list/search: ?q=&tags=&mode=text|smart|hybrid&cursor=
GET    /memes/{id}                 metadata, OCR text, tags, processing state
PATCH  /memes/{id}                 rename, set tags, edit OCR text
DELETE /memes/{id}                 (to trash? see Q-TRASH)
GET    /memes/{id}/file            original
GET    /memes/{id}/thumb?w=        thumbnail
POST   /memes/bulk                 bulk tag/untag/delete

# tags
GET/POST/PATCH/DELETE /tags        name, color
GET    /tags/suggestions           pending suggestions; POST accept/reject; undo auto-tags

# editor
POST   /documents                  {base_meme_id} → new layered document
GET    /documents/{id}             full document (layers, canvas, revision)
PUT    /documents/{id}             replace whole document (If-Match)
POST   /documents/{id}/layers      add layer (any type, incl. raw SVG)
PATCH  /documents/{id}/layers/{lid}
DELETE /documents/{id}/layers/{lid}
POST   /documents/{id}/layers/{lid}/move   reorder
POST   /documents/{id}/undo | /redo
GET    /documents/{id}/svg         compiled SVG (what the browser previews)
GET    /documents/{id}/render?format=png|webp|jpeg&scale=
POST   /documents/{id}/save        → new meme (original untouched), keeps link to document
POST   /render                     stateless: document JSON in → image out (for agents)

# assets & system
GET    /fonts                      available fonts (also served for @font-face)
POST   /stickers  GET /stickers    sticker images
GET    /jobs  GET /jobs/{id}       background work progress
GET    /health  GET /info          version, enabled features (OCR, smart search)
```

## 5. Editor document model

A document is an ordered stack of layers over a canvas. **Every layer compiles to an SVG
fragment**; the server concatenates them into one SVG and renders it with `resvg`. The
browser previews that same SVG, so preview and export match.

```jsonc
{
  "id": "doc_…", "revision": 7,
  "canvas": { "width": 1080, "height": 1080, "background": null,
              "crop": null },                 // see Q-CROP
  "layers": [                                   // bottom → top
    { "id": "l1", "type": "image", "source": { "meme": "m_…" }, "locked": true, …common },
    { "id": "l2", "type": "text", "text": "WHEN THE API", "font": "anton",
      "size": 96, "fill": "#fff", "stroke": "#000", "stroke_width": 6,
      "align": "center", "box_width": 1000, "uppercase": true, …common },
    { "id": "l3", "type": "shape", "shape": "arrow", "from": [..], "to": [..],
      "stroke": "#f00", "stroke_width": 8, …common },
    { "id": "l4", "type": "drawing", "strokes": [{ "points": [[x,y,pressure]…],
      "color": "#000", "width": 6 }], "erase": [ …eraser strokes, masked on this layer only… ] },
    { "id": "l5", "type": "svg", "markup": "<svg viewBox='0 0 100 100'>…</svg>", …common }
  ]
}
// common: name, visible, opacity, transform {x, y, width, height, rotation}, blend?
```

- **Raw SVG layer:** arbitrary SVG markup placed into the layer's box. Sanitized on write:
  no scripts, event handlers, `foreignObject`, or external `href`s (only `data:` URIs and
  references to this instance's memes/stickers). `resvg` never executes scripts, but the
  browser preview would, hence sanitizing.
- **Eraser** writes erase strokes into a drawing layer's own mask, so it can never touch
  text or images — the same guarantee as upstream.
- **Undo/redo:** every mutation creates a revision; `undo`/`redo` move a pointer through
  history. Agents can also `GET /documents/{id}/revisions`.
- **Fonts:** Impact, Arial and Times New Roman are proprietary. Bundle metric-similar free
  fonts _(default)_: Anton (Impact-like), Liberation Sans (Arial), Liberation Serif
  (Times). See Q-FONTS.
- **Live editing:** during a drag the browser moves the layer's SVG locally, then sends
  one `PATCH` on drop; the server's compiled SVG is the source of truth. See Q-PREVIEW.

## 6. Repository layout (planned)

```
server/          Rust crate (Axum)
web/             SvelteKit SPA
docs/            openapi.json (generated), agents.md, document-model.md
nix/             NixOS module, package
flake.nix        dev shell, packages, checks
```

## 7. Milestones

- **M0 — spikes.** OCR in Rust on 20 real memes (accuracy, speed, memory); CLIP ONNX
  embeddings; `resvg` rendering a text+outline+SVG layer stack with bundled fonts.
  Done when each spike runs from `nix develop` and its numbers are written in `docs/spikes.md`.
- **M1 — library.** Upload/dedupe, list, thumbnails, rename, delete, tags, FTS search on
  filename, OpenAPI + `/api/docs`, auth, NixOS module. Web: grid, search box, upload, tags.
- **M2 — OCR search.** Job queue, OCR worker, OCR text in search, processing state in UI.
- **M3 — editor.** Document model, all layer types incl. raw SVG, history, compile+render,
  save-as-new. Web editor with layer panel and drag handles. `docs/agents.md` editing guide.
- **M4 — smart search + tag suggestions.**
- **M5 — import from link** (X, Reddit, Bluesky, Imgur).
- **M6 — polish:** PWA/share target, mobile layout, export/backup (per answers).

## Open questions

Each has an ID so answers can reference it. _(default)_ = what we do if unanswered.

**Users & access**
- **Q-USERS** Single user per instance, or multiple accounts with private libraries? Shared libraries between users? _(default: single user)_
- **Q-AUTH** How do people log in — password, OIDC (Authelia/Authentik/Kanidm), reverse-proxy header auth, or none (trust the network/Tailscale)? _(default: password + API tokens)_
- **Q-TOKENS** Should API tokens have scopes (e.g. read-only, edit-only) for agents? _(default: read / write scopes)_
- **Q-PUBLIC** Public share links for a single meme (`/s/<token>`, optional expiry)? _(default: no)_

**Library**
- **Q-STORAGE** Content-addressed blobs only, or also a human-readable folder of real files (named by title) that stays in sync, so the library is usable without the app? Should edits to that folder made outside the app be picked up? _(default: blobs only)_
- **Q-FOLDERS** Tags only (like memeity), or folders/collections too? _(default: tags only)_
- **Q-TRASH** Delete immediately or move to trash with restore? _(default: trash, 30 days)_
- **Q-DUPES** Exact duplicates are rejected by hash. Detect near-duplicates (perceptual hash) too? _(default: no)_
- **Q-FORMATS** Accepted formats: PNG, JPEG, WebP, AVIF, HEIC? Keep originals byte-exact or re-encode? Max file size? _(default: PNG/JPEG/WebP/AVIF, byte-exact, 50 MB)_
- **Q-VIDEO** GIFs are dropped — are short videos (mp4/webm) also out? _(default: out)_
- **Q-MIGRATE** Import an existing memeity library (the Drive/local `memeity` folder + `.meta` OCR/tag data)? _(default: import plain folder of images; `.meta` if format is stable)_
- **Q-METADATA** Extra fields beyond title/tags/OCR: source URL, notes, favorite, "times copied", date added? _(default: source URL, favorite, date added)_
- **Q-EXPORT** Full backup/export endpoint (zip of images + JSON metadata)? _(default: yes)_

**Search & ML**
- **Q-SEARCH** Smart search (CLIP) on by default, opt-in, or left out of v1? _(default: opt-in setting)_
- **Q-OCR-LANG** Which languages must OCR read? (Affects the PaddleOCR model choice; Polish, Cyrillic, CJK?) _(default: Latin script incl. Polish diacritics)_
- **Q-HARDWARE** What hardware will host it — CPU only? GPU? Raspberry Pi/ARM? RAM budget? _(default: x86-64 CPU, ≤1 GB RAM)_
- **Q-SUGGEST** Keep tag suggestions with auto-tagging, suggestions only, or drop? _(default: suggestions only; auto-tag later)_
- **Q-OCR-EDIT** Can users correct OCR text by hand (and does re-OCR keep their correction)? _(default: yes, manual text wins)_
- **Q-RANKING** Search result order: relevance, recent, most used? _(default: relevance, then recency)_

**Editor**
- **Q-PREVIEW** You said rendering happens on the backend. OK for the browser to preview the server-compiled SVG and move layers locally while dragging (one request on drop), or should every intermediate frame be a server-rendered PNG? _(default: SVG preview, server renders the final image)_
- **Q-FONTS** Free look-alikes (Anton, Liberation Sans/Serif) acceptable? Allow uploading custom fonts? _(default: bundled look-alikes + font upload)_
- **Q-REEDIT** When an edit is saved as a new meme, keep its layered document so it can be re-edited later? _(default: yes)_
- **Q-CROP** Crop, rotate and canvas resize (e.g. add a white caption bar above the image) — in scope? _(default: yes, canvas-level)_
- **Q-LAYER-TYPES** Other layer types: image from another meme (collage), blur/pixelate region, emoji? _(default: meme-as-sticker yes, blur later)_
- **Q-TEMPLATES** Meme templates (blank formats with predefined text boxes, e.g. two-panel)? _(default: later)_
- **Q-SVG-SAFETY** Raw SVG layers: is sanitizing (no scripts/external refs) enough, or should they be limited to a whitelist of elements? _(default: sanitize)_
- **Q-COLLAB** Two people/agents editing one document at the same time: is "last write fails with 409, reload" OK, or do you want live collaboration? _(default: 409)_

**Agents & API**
- **Q-MCP** Besides the REST API + OpenAPI, ship an MCP server (e.g. `/mcp` endpoint) so agents get native tools? _(default: yes, M3, thin wrapper over the same handlers)_
- **Q-AGENT-INPUT** Should agents be able to edit by sending a whole document JSON (`PUT`), granular layer ops, or both? _(default: both)_
- **Q-WEBHOOKS** Events for integrations (meme added, OCR done)? _(default: no)_

**Frontend & UX**
- **Q-CLIENTS** Mobile-friendly/PWA with Android share-target ("share image to memeity")? _(default: responsive + PWA in M6)_
- **Q-COPY** Copy-to-clipboard as PNG is the main action — anything else on click (download, open, share link)? _(default: copy; download in menu)_
- **Q-LOOK** Match upstream memeity's look closely, or our own design? _(default: own design, same feel)_
- **Q-I18N** UI language(s): English only, or Polish too? _(default: English)_

**Project & deployment**
- **Q-NAME** Project name — `memeity-web` ok? (Upstream author's permission/branding?) _(default: memeity-web, credit upstream)_
- **Q-LICENSE** Upstream is GPL-3.0. Reusing its code means GPL-3.0 (or AGPL-3.0 for a network service). Which license? _(default: AGPL-3.0)_
- **Q-REPO** Push to GitHub? Public or private? _(default: local only until you say)_
- **Q-DEPLOY** Target deployment: NixOS module in your NixOS-config, Docker image, or both? Behind which reverse proxy? _(default: NixOS module first, OCI image later)_
- **Q-FRAMEWORK** Agree with Rust+Axum / SvelteKit? Any language you want to avoid or prefer? _(default: as recommended)_
- **Q-SCALE** Roughly how many memes do you have now (100? 10k?)? _(default: plan for 50k)_
