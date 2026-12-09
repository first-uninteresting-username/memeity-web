# memeity-web

A meme folder for the modern era — on your own server.

Self-hosted take on [memeity](https://memeity.stelle.codes/): upload memes, find them by
filename, text in the image (OCR) or what they show, tag them, and edit them with a
layer-based editor (including raw SVG layers). Everything runs on the server behind a
documented API, so you can build your own frontend or let agents use it.

Status: M6 (library, search, OCR, layer editor, templates, MCP, share links, import from
links, export/import, installable PWA with a share target). See [PLAN.md](PLAN.md).

## Run

```sh
docker build -t memeity .
docker run -p 8080:8080 -v memeity-data:/data -e MEMEITY_PASSWORD='choose a password' memeity
```

Then open http://localhost:8080. API docs: `/api/docs`. Agent guide: [docs/agents.md](docs/agents.md)
(also at `/llms.txt`). MCP: `/mcp`, with the same credentials.

| Env | Default | |
|---|---|---|
| `MEMEITY_PASSWORD` | – | Sets the password at startup. Without it, the first visitor chooses one. |
| `MEMEITY_PUBLIC_URL` | – | Public base URL (share links, PWA, `Secure` cookies when https). |
| `MEMEITY_DATA` | `/data` | Library and database. |
| `PORT` | `8080` | |
| `MEMEITY_MODELS` | `./models` (`/app/models` in the image) | OCR models. |
| `MEMEITY_OCR_THREADS` | `1` | CPU threads for OCR. |
| `MEMEITY_FONTS` | `./assets/fonts` (`/app/fonts` in the image) | Editor fonts (Anton, Noto Emoji). |

## Develop

Tools come from the Nix dev shell (`nix develop`).

```sh
scripts/fetch-models.sh                     # OCR models into ./models (once)
cargo run -p memeity-server                 # API on :8080 (data in ./data)
cd web && npm install && npm run dev        # UI with hot reload, proxies /api to :8080
cargo test                                  # includes the docs/openapi.json drift check
UPDATE_OPENAPI=1 cargo test -p memeity-server --test api openapi_spec_is_committed  # after API changes
cd web && npm run check                     # types, regenerated from docs/openapi.json
```

License: AGPL-3.0. Bundled font: Anton (SIL OFL 1.1, `assets/fonts/`).
