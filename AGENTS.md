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
- **Originals are immutable.** Editing produces a new meme; uploaded bytes are never rewritten.
- **Raw SVG is untrusted.** Sanitize on write (no scripts, event handlers, `foreignObject`,
  external references).

## Out of scope

Keyboard shortcuts, Google Drive sync, and GIFs were dropped on purpose. Keep the code free
of them unless PLAN.md changes.

## Environment

- NixOS host: get tools from the repo's `flake.nix` dev shell (`nix develop`), never install
  imperatively.
- Upstream memeity (https://github.com/purestellenium/memeity, GPL-3.0) is a reference for OCR,
  CLIP, and UI behaviour. Copying its code carries its license; check PLAN.md Q-LICENSE first.
