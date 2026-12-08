# memeity-web

Self-hosted web reimplementation of [memeity](https://memeity.stelle.codes/): a meme library
whose server owns storage, OCR, search, and layer-based editing/rendering, behind a documented
HTTP API. The web frontend is just one client.

**Read [`PLAN.md`](PLAN.md) before starting any work** — scope, architecture, document model,
milestones, and open questions live there. When a decision in PLAN.md changes, update it in the
same commit; it is the single source of truth for design.

## Invariants

- **API-first.** Every capability the web UI has is an API endpoint first. The frontend calls
  the generated client only; it never computes search, OCR, or final renders itself. If you
  need logic in the UI, ask whether an agent using the API would need it too — then it belongs
  on the server.
- **Spec from code.** The OpenAPI spec is generated from server code. Every new or changed
  endpoint ships with its schema, examples, and an updated `docs/openapi.json`; agent-facing
  workflows go in `docs/agents.md`.
- **Documents compile to SVG.** Each editor layer type compiles to an SVG fragment; the server
  renders the stack with `resvg`. A new layer type is done when it compiles, renders, survives
  undo/redo, and has a render snapshot test.
- **Originals are immutable after import.** Upload may re-encode once; after that, editing
  produces a new meme file and the layered document is always kept.
- **The library folder is real.** `library/` on disk mirrors the app's folders and titles both
  ways; every move/rename/delete goes through the code path that keeps disk and DB in sync.
- **Cheap by default.** One user, <1k memes, weak hardware: prefer the simple in-process
  solution (SQLite, brute force, no extra services) over anything that needs a second container.
- **Raw SVG is untrusted.** Sanitize on write (no scripts, event handlers, `foreignObject`,
  external references).

## Out of scope

PLAN.md §2 "Out" lists features dropped on purpose (shortcuts, Drive sync, GIFs/video, CLIP
search, tag suggestions, multi-user, …). Check it before adding a feature.

## Environment

- NixOS host: get tools from the repo's `flake.nix` dev shell (`nix develop`), never install
  imperatively.
- Shipped as one Docker image (`Dockerfile`) deployed on Orchard with a volume at `/data`.
  The image must run offline: models and the font are baked in.
- License: AGPL-3.0. Upstream memeity (https://github.com/purestellenium/memeity, GPL-3.0) is a
  reference for OCR and UI behaviour; GPL code may be adapted with attribution.
