# memeity-web — plan

Status: **decisions recorded (2026-12-08); a few follow-ups open in [§9](#9-open-follow-ups).**
This file is the single source of truth for scope and design. Change it in the same commit as
any change that departs from it.

## 1. Goal

A self-hosted reimplementation of [memeity](https://memeity.stelle.codes/) ("a meme folder
for the modern era") as a web app. Memes live on **your own server**, not Google Drive.

Two parts:

- **Server**: owns everything, including storage, metadata, OCR, search, templates, the
  layer editor's document model, and rendering. It exposes a documented HTTP API and an
  MCP endpoint.
- **Web frontend**: one client of that API, holding no logic the API doesn't also expose.
  Anyone can write another frontend, and agents can drive the whole app (including editing
  memes) through the API alone.

Target: **one user per instance, fewer than ~1k memes, fairly weak hardware** (small VPS or
container with a fraction of a CPU and well under 1 GB RAM). Every design choice below should
stay cheap at that size. Simple beats clever.

## 2. Scope

### In

| Feature | Notes |
|---|---|
| Library | Upload by file picker, drag-and-drop, paste, and Android share target. Formats: PNG, JPEG, WebP, stored byte for byte (no re-encode; AVIF/HEIC not supported: no cheap pure-Rust decoder). Exact duplicates (SHA-256) are reported as `duplicate`; uploading a trashed image restores it. |
| Folders | Nested folders that mirror a real folder tree on disk (§4). |
| Tags | Color-coded, bulk tag/untag, `#tag` in the query. |
| Metadata | Title, folder, tags, OCR text (user-editable), source URL, notes, favorite, times copied, date added. |
| Search | Title + tags + OCR text + notes in an SQLite FTS5 **trigram** index: every word or "phrase" must match as a substring (tolerates OCR gluing words, allows partial words); `#tag` filters; words under 3 characters fall back to `LIKE`. Result order: relevance (bm25), newest, oldest, most copied, title, or random (seeded shuffle; the cursor keeps the seed so pages don't repeat); default order is a setting. |
| Feed | Any library view (all memes, favorites, a folder, a tag, a search) as a full-screen vertical feed, one meme per screen, shuffled (`sort=random`). Each meme can be favorited (button or double-tap), shared (link), copied, and given notes. |
| OCR | English only. Runs on the server, once per image. Manual corrections win over re-OCR. |
| Trash | Deleted memes go to trash; restore or purge; auto-purge after N days (configurable, default 30). |
| Share links | Public read-only link per meme. Every link has an expiry chosen at creation (`expires_in` seconds, 1 minute to 1 year, default 7 days) and can also be revoked early. Expired links return 410 for 30 days, then are deleted. Revoked links, and memes in the trash, return 404. Copying is the primary action, sharing is secondary. |
| Import from link | X, Reddit, Bluesky, Imgur post URL → every image saved at full size, named after the post, `source_url` kept. Fetches only those sites' APIs and image hosts over HTTPS (redirects too). Imgur albums aren't supported (they need an API key). Reddit refuses many servers: that's a clear 502. GIFs and videos are refused (§2 Out). |
| Editor | Layers: image, text, shape (rect/ellipse/line/arrow), drawing (with an eraser that only touches drawings), **raw SVG**. Move/resize/rotate, undo/redo every step, crop, rotate, canvas resize (e.g. add a caption bar). |
| Templates | User-defined layered documents with placeholder slots, used to start new memes (§6). |
| Export/import | Whole library as one zip (images + JSON metadata + editor documents + templates), importable into another instance. |
| API | REST + OpenAPI 3.1 generated from code, interactive docs, agent guide, MCP endpoint. |
| UI | Phone-friendly, installable PWA (desktop + Android; iOS is not a target), own design built on one published design system (§9 F-DESIGN). English only. |

### Out (on purpose)

- Keyboard shortcuts.
- Google Drive sync.
- GIFs, video.
- Smart/semantic (CLIP) search: costly on weak hardware and small libraries don't need it.
  The search module stays pluggable so it can be added later.
- Tag suggestions/auto-tagging.
- Near-duplicate detection.
- Multiple users, token scopes, webhooks, live collaboration.
- Importing an existing memeity (Drive) library.
- Font choice: there is one bundled font (§9 F-FONT), plus an emoji fallback (§9 F-EMOJI).

## 3. Stack

| Part | Choice | Why |
|---|---|---|
| Server | **Rust + Axum** | Small memory footprint for weak hardware; one binary in a small Docker image. |
| Rendering | **`resvg` / `tiny-skia`** | Every editor document compiles to SVG; `resvg` renders it without a browser. |
| OCR | **PaddleOCR PP-OCRv6 small** via `oar-ocr` (ONNX Runtime through `ort`, linked statically) | Chosen in the M0 spike ([docs/spikes.md](docs/spikes.md)): 97 % vs. 85 % search recall over `ocrs` at the same speed; ~290 MiB peak RAM while OCR runs. Same engine as upstream memeity. |
| DB | **SQLite** (`sqlx`), FTS5 | Single file next to the library; plenty for <1k memes. |
| API docs | **`utoipa`** → OpenAPI 3.1, Scalar UI at `/api/docs` | Spec is generated from the handlers, so it can't drift. |
| MCP | **`rmcp`** (official Rust MCP SDK), Streamable HTTP at `/mcp` | Thin wrapper: each tool calls the REST router in-process with the caller's credentials. |
| Frontend | **SvelteKit SPA** (`adapter-static`), TypeScript, client generated by `openapi-typescript` + `openapi-fetch`, components from `m3-svelte` (§9 F-DESIGN) | Small bundle; upstream UI is Svelte; static output is served by the server itself. |
| Packaging | **Dockerfile** (multi-stage: node build → cargo build → slim runtime) | Deployed on Orchard; one container, one volume. |
| Dev env | `flake.nix` dev shell | Host is NixOS; nothing installed imperatively. |

## 4. Storage

One data volume (`/data` in the container):

```
/data
  library/            ← the human-readable folder tree; app folders == directories
    reaction/
      this is fine.webp
    work/…
  .memeity/
    db.sqlite         ← metadata, FTS index, documents, templates, history, jobs
    thumbs/           ← derived, safe to delete
    trash/            ← trashed files, original relative path kept in DB
    assets/           ← sticker images and template-only images
  fonts/              ← the bundled font (baked into the image, not the volume)
```

- **The folder tree is real.** Creating, renaming, and moving folders or memes in the app does
  the same on disk. The filename is the meme title (sanitized; collisions get ` (2)`).
- **Changes made outside the app are picked up.** A filesystem watcher plus a periodic rescan
  (cheap at <1k files) reconciles by content hash: new file → new meme (queued for OCR); moved or
  renamed file → same meme, new path; deleted file → meme moved to trash.
- Each meme has a stable ID in the DB, keyed to its content hash, so moving a file outside the
  app keeps its tags, OCR text, and documents.
- Saved edits are new files (originals are never rewritten); the layered document stays in the
  DB and links to the rendered file.
- All disk+DB changes go through `server/src/library` under one lock. Writes go to a
  `.memeity-tmp-*` file and are renamed into place; rescans skip dotfiles and symlinks.
- A file deleted outside the app puts its meme in the trash *without a file*: it can't be
  restored until the same image reappears (upload or rescan), which restores it with its
  metadata. Deleting a folder that holds files memeity doesn't manage is refused.
- The watcher (`notify`) triggers a debounced rescan; a full rescan also runs at startup and
  every 10 minutes. Rescans hash only files whose size or mtime changed.
- Thumbnails come in widths 160/320/640 (JPEG, or PNG when the image has alpha), cached
  under `.memeity/thumbs/` by content hash. `GET /memes/{id}/file?format=png` converts on the
  server, because browsers can only put PNG on the clipboard.

## 5. API

- REST + JSON under `/api/v1`. Uploads use `multipart/form-data`; images are returned as image
  responses.
- **Spec generated from code** at `/api/openapi.json`, interactive docs at `/api/docs`. The
  committed `docs/openapi.json` must match the generated spec (CI check), so API changes show up
  in diffs.
- `docs/agents.md` + `/llms.txt`: a task-oriented guide ("find a meme", "caption it", "add an
  SVG layer", "render and save", "start from a template").
- **Auth (single user):**
  - One password, set by env var / first-run setup, stored as an Argon2 hash.
  - `POST /auth/login {password}` → token. The browser keeps it in an HttpOnly cookie; scripts
    use `Authorization: Bearer`.
  - Long-lived API tokens can be created/revoked in settings. They have full permissions.
  - HTTP Basic with the password is also accepted, so `curl -u :password` works.
  - Login is rate-limited: 5 failed password checks per minute, counted globally (one user;
    client IPs behind the ingress aren't trustworthy), then `429` + `Retry-After`.
  - Unauthenticated routes: share links, `/health`, the spec and docs, and the auth entry
    points (`GET /auth/session`, `POST /auth/login`, `POST /auth/setup` until a password is
    set). A test checks every other operation in the spec rejects anonymous calls.
  - Without `MEMEITY_PASSWORD`, the first visitor sets the password (`POST /auth/setup`).
    Changing the env var replaces the password at startup and signs out browser sessions.
- Errors: RFC 9457 `application/problem+json`. Lists: cursor pagination.
- Editor writes use the document `revision` with `If-Match`; a stale write gets `409` and the
  client reloads. There is no live collaboration.

### Endpoint sketch

```
# auth
POST   /auth/login   POST /auth/logout   GET/POST/DELETE /auth/tokens

# library
POST   /memes                      upload (multipart, many files, optional folder)
POST   /memes/import               {url} → X/Reddit/Bluesky/Imgur post images
GET    /memes                      ?q=&folder=&tags=&favorite=&sort=&seed=&cursor=
GET    /memes/{id}                 metadata, OCR text, tags, processing state
PATCH  /memes/{id}                 title, folder, tags, ocr_text, notes, favorite, source_url
POST   /memes/{id}/copied          increment "times copied" (feeds sort=most_copied)
DELETE /memes/{id}                 → trash
GET    /memes/{id}/file  GET /memes/{id}/thumb?w=
POST   /memes/bulk                 move / tag / untag / trash many
GET    /trash  POST /trash/{id}/restore  DELETE /trash/{id}  DELETE /trash

# folders & tags
GET/POST/PATCH/DELETE /folders     nested; rename/move mirror on disk
GET/POST/PATCH/DELETE /tags        name, color

# sharing
POST   /memes/{id}/share {expires_in}  GET /shares  DELETE /shares/{token}
GET    /s/{token}                  public image (no auth)
POST   /share-target               PWA share target (handled by the service worker)

# editor
POST   /documents                  {base_meme_id} | {template_id, fill?} | {width,height}
GET    /documents/{id}             layers, canvas, revision
PUT    /documents/{id}             replace whole document (If-Match)
POST   /documents/{id}/layers      add a layer (any type, incl. raw SVG)
PATCH  /documents/{id}/layers/{lid}
DELETE /documents/{id}/layers/{lid}
POST   /documents/{id}/layers/{lid}/move     {index}
PATCH  /documents/{id}/canvas      crop / rotate / resize / background
POST   /documents/{id}/undo  POST /documents/{id}/redo  GET /documents/{id}/revisions
GET    /documents/{id}/svg         compiled SVG (what the browser previews)
GET    /documents/{id}/render?format=png|webp|jpeg&scale=
POST   /documents/{id}/save        → new meme file (or update the meme this doc already produced)
POST   /render                     stateless: document JSON → image

# templates
GET/POST /templates   GET/PATCH/DELETE /templates/{id}   GET /templates/{id}/thumb?w=
POST   /documents/{id}/save-as-template   {name?, template_id?} → new template, or over one

# assets & system
POST/GET /assets                   images used as stickers or in templates
GET    /fonts/{name}               the bundled font, for @font-face in previews
GET    /settings  PATCH /settings  default sort, trash retention, …
GET    /export  (zip)   POST /import (zip, merges; up to 8 GiB, streamed to disk)
GET    /jobs  GET /jobs/{id}       OCR / import / rescan progress
GET    /health  GET /info  GET /llms.txt (docs/agents.md)

# MCP
POST   /mcp                        Streamable HTTP; same auth as REST
```

MCP tools are a curated subset with agent-friendly names, for example `search_memes`,
`get_meme`, `create_document`, `add_layer`, `update_layer`, `render_document`,
`save_document`, `list_templates`. Image-returning tools return MCP image content.

## 6. Editor and templates

A document is an ordered stack of layers over a canvas. **Every layer compiles to an SVG
fragment.** The server joins them into one SVG and rasterizes it with `resvg`. The browser
previews that same SVG (with the font from `/fonts`), so the preview matches the export.

```jsonc
{
  "id": "d_…", "revision": 7, "can_undo": true, "can_redo": false,
  "base_meme_id": "m_…", "meme_id": "m_…" /* set once saved */,
  "canvas": { "width": 1080, "height": 1200, "background": "#fff", "rotation": 0 },
  "layers": [                                    // bottom → top
    { "id": "base", "type": "image", "source": { "meme": "m_…" }, …common },
    { "id": "l2", "type": "text", "text": "WHEN THE API", "size": 96, "fill": "#fff",
      "stroke": "#000", "stroke_width": 0.08 /* × size */, "align": "center",
      "line_height": 1.15, "uppercase": true, …common },
    { "id": "l3", "type": "shape", "shape": "arrow", "stroke": "#f00", "stroke_width": 8,
      "fill": null, "corner_radius": 0, …common },
    { "id": "l4", "type": "drawing", "view": [1080, 1200],
      "strokes": [{ "points": [[x,y]…], "color": "#000", "width": 6 }],
      "erase":   [{ "points": [[x,y]…], "width": 20 }], …common },
    { "id": "l5", "type": "svg", "markup": "<svg viewBox='0 0 100 100'>…</svg>", …common }
  ]
}
// common: name, visible, locked, opacity, transform { x, y, width, height, rotation },
//         slot (template slot name; image and text layers only)
// image source: { meme } | { asset } | null (null only for an empty image slot)
```

- **Every layer is a box.** `transform` places it; the content is drawn in the box's own
  coordinates and rotates around the box center, so move/resize/rotate work the same for every
  type. Lines and arrows run left to right through the box middle (rotate to aim them); a
  drawing's points live in its `view` space, scaled to the box; an SVG layer scales by its
  `viewBox`. The server sets a text layer's height from its wrapped lines.
- **Crop and caption bars are one operation**: `PATCH /canvas {extend: {top, right, bottom,
  left}}` grows (positive) or crops (negative) the canvas and shifts every layer, so nothing
  moves on the picture. Canvas `rotation` (0/90/180/270) turns the whole result.
- **Text**: one font (Anton) with Noto Emoji as a per-glyph fallback. The server wraps lines by
  measuring with usvg, so the browser never re-wraps; the outline is drawn under the fill
  (`paint-order: stroke`).
- **Edits are JSON merge patches** (RFC 7396) on a layer, so a client sends only what changed.


- **Rasterization.** Uploaded memes are bitmaps already, and they stay as uploaded (possibly
  re-encoded). An image layer embeds the bitmap untouched. Rasterizing happens only:
  1. when an edit is **saved**: the document is rendered to a WebP/PNG file in `library/` so it
     can be copied, shared, OCR'd and searched like any meme. The layered document is
     **always kept**, so the meme can be re-edited without loss;
  2. on demand (`/render`, previews of saved edits, thumbnails).
  Templates are **never rasterized** for storage. They are documents and only render
  thumbnails for the picker.
- **Templates** are documents with named **slots**: image and text layers with a `slot` name
  (`[A-Za-z0-9_-]`, unique per document). `POST /documents {template_id, fill: {top: "…",
  image: "m_…"}}` creates a filled document in one call, so an agent can make a meme from a
  template in one request: a text slot gets the string; an image slot gets a meme/asset id
  (or a source object), fitted into the slot's box with its aspect ratio kept (no cropping).
  Unknown slot names are a `400` that lists the real ones. Filled layers keep their `slot`, so
  a filled document can be saved as a template again. Templates are user-defined: build a
  document, then "save as template" (new, or over the template it came from), or
  `POST /templates` with content.
- **Templates are self-contained**: when one is stored, image slots are emptied (`source:
  null`, drawn as a grey placeholder) and pictures from the library are copied into assets, so
  trashing a meme can't break a template. An asset a template uses can't be deleted (`409`).
  Templates have no revision history; a document remembers its `template_id`.
- **Empty image slots**: a document may still have them (fill later in the editor; setting the
  source of an empty slot fits the picture into its box). Saving such a document as a meme is
  refused (`409`, naming the slots) unless the layer is hidden or deleted.
- **Raw SVG layer**: rebuilt from an element/attribute whitelist on write (no scripts, styles,
  event handlers, `foreignObject`, animation, DTDs or external references; images only as
  `data:` URIs or this instance's meme/asset URLs), and IDs are prefixed per layer at compile
  time. `resvg` never runs scripts and its image resolver only gets this instance's files;
  sanitizing protects the browser preview, which inlines the SVG.
- **Eraser** writes into a drawing layer's own `erase` mask, so it can't touch text or images.
- **Undo/redo**: each mutation stores the whole content as a revision (the last 300 are kept);
  undo/redo move a pointer through them. A new change after an undo discards the redo branch.
- **Dragging** moves the layer locally in the browser and sends one `PATCH` on drop. The server's
  compiled SVG stays the source of truth.

## 7. Deployment

- `Dockerfile`, multi-stage, final image based on debian-slim or distroless. It contains the
  server binary, the built SPA, the font, and the OCR model, so the container never downloads
  anything at runtime.
- Config via env: `MEMEITY_PASSWORD` (or first-run setup), `MEMEITY_DATA=/data`,
  `MEMEITY_PUBLIC_URL` (for share links and the PWA), `PORT`.
- Runs on **Orchard** as one service with one persistent volume at `/data`, behind its HTTPS
  ingress. HTTPS is required for the PWA install and share target.
- Health check: `GET /health`.

## 8. Milestones

Each milestone is done when its features work through the API, have tests, appear in
`docs/openapi.json`, and work in the web UI.

- **M0: spikes.** ✅ Done 2026-12-08, see [`docs/spikes.md`](docs/spikes.md): OCR engine
  (PaddleOCR), `resvg` rendering of every layer type with the bundled font (preview matches
  export), Docker image size estimated (~140 MiB; measured in M1).
- **M1: skeleton.** Cargo + SvelteKit + flake dev shell + Dockerfile + CI (fmt, clippy, tests,
  OpenAPI drift check). Auth. `/health`, `/info`, `/api/docs`. Deploy an empty instance to
  Orchard. _Status 2026-12-09: done; live on Orchard (auto-deploys `main`). Orchard's health
  check must probe port 8080 (it defaulted to 80)._
- **M2: library.** Upload, real folder tree, watcher/rescan, thumbnails, metadata, tags,
  folders, trash, FTS search with sorts, copy counter. Web: grid, search, folders, tags,
  upload/paste/drop, copy. _Status 2026-12-09: done (PR #2)._
- **M3: OCR.** Job queue, OCR worker, editable OCR text, processing state in UI.
  _Status 2026-12-09: done. Jobs live in the `jobs` table; one worker runs them in order and
  holds the engine only while the queue has work. `GET /jobs`, `GET /jobs/{id}`,
  `POST /memes/{id}/ocr` (`force` for hand-corrected text), bulk `ocr`. Models are fetched
  with `scripts/fetch-models.sh` locally and baked into the image (`MEMEITY_MODELS`)._
- **M4: editor.** Document model, every layer type, canvas ops, history, compile+render, save.
  Web editor with a layer panel and touch-friendly handles. `docs/agents.md` editing guide.
  _Status 2026-12-09: done. Also: assets (stickers) and `/fonts` for the preview._
- **M5: templates + MCP.** _Status 2026-12-09: done. Templates: API, editor slot field, save
  as template, Templates page with a fill form. MCP: `/mcp` (rmcp 3.12, stateless, JSON
  responses) with 19 tools (18 in M5, plus `share_meme` in M6) that call the REST router in-process with the caller's
  credentials, so they can't drift from REST; rmcp's loopback-only `Host` check is off
  because every request is authenticated. `/llms.txt` serves `docs/agents.md`._
- **M6: sharing, import-from-link, export/import zip, PWA + share target.** _Status
  2026-12-09: done. Export zip: `memeity.json` plus `library/…` as on disk plus `assets/…`.
  Trash, history, share links, tokens and settings are left out. Import merges (folders by
  path, tags by name, existing images keep their details) and doesn't re-run OCR. PWA:
  manifest, icons, and a service worker that only handles the share target (no caching).
  Link imports use reqwest with rustls and ring (no cmake). **Deploying:** Orchard's
  ingress protection must let `/s/`, `/mcp`, `/api/` (memeity's own auth), the manifest
  and the service worker through, or share links and agents can't reach the app._

## 9. Open follow-ups

Unanswered items use the recommendation.

- **F-DESIGN**: **Material Design 3**, built with [`m3-svelte`](https://www.npmjs.com/package/m3-svelte)
  (Svelte 5), adopted 2026-12-09. Colors are generated from one seed, dark blue `#1e3a8a`
  (2026-12-12), with the FIDELITY variant so the navy stays saturated (`web/scripts/theme.js`
  → `web/src/theme.css`, `npm run theme`). Use m3-svelte components where one exists; pieces
  it lacks (navigation drawer, top app bar, search bar, the meme viewer) are hand-built from
  its tokens and `m3-layer`. UI font: Google Sans Flex (OFL), bundled from npm, so nothing
  is fetched at runtime. Icons: Material Symbols via `@ktibow/iconset-material-symbols`.
- **F-FONT**: the one bundled font. Recommendation: **Anton** (free Impact-style meme font,
  SIL OFL). For a plain sans instead: Inter. Used for the M0 render spike; the file lives in
  `assets/fonts/`.
- **F-EMOJI**: Anton has no emoji, and memes use them in captions. _Decided 2026-12-09:_
  bundle **Noto Emoji** (monochrome, OFL) as a glyph *fallback only*, so it is not a second
  font choice (§2 Out). Done in M4 (`assets/fonts/NotoEmoji.ttf`); resvg falls back per glyph.
