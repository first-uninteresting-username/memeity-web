# memeity for agents

A task-oriented guide to driving memeity through its HTTP API. The full reference is the
OpenAPI 3.1 spec at `/api/openapi.json` (rendered at `/api/docs`, committed as
[`openapi.json`](openapi.json)). Everything the web UI can do is available here.

## Conventions

- Base path: `/api/v1`. JSON in and out, except uploads (multipart) and images.
- Errors are RFC 9457 problem details (`application/problem+json`):
  `{"type": "about:blank", "title": "Unauthorized", "status": 401, "detail": "…"}`.
  Read `detail`: it says what to do next.
- Timestamps are Unix seconds.

## Authenticate

Pick one:

```sh
# 1. HTTP Basic with the instance password (username is ignored)
curl -u :PASSWORD https://memes.example.com/api/v1/info

# 2. A long-lived API token (best for agents): create it once…
curl -u :PASSWORD -X POST https://memes.example.com/api/v1/auth/tokens \
  -H 'content-type: application/json' -d '{"name": "my agent"}'
# → {"id": "tok_…", "name": "my agent", "token": "memeity_…", …}   (token shown only once)
# …then send it on every request:
curl -H 'authorization: Bearer memeity_…' https://memes.example.com/api/v1/info

# 3. A session (what the browser uses; also set as an HttpOnly cookie)
curl -X POST https://memes.example.com/api/v1/auth/login \
  -H 'content-type: application/json' -d '{"password": "PASSWORD"}'
```

Only these work without credentials: `GET /health`, `GET /api/v1/auth/session`,
`POST /api/v1/auth/login`, `POST /api/v1/auth/setup` (only until a password is set),
and the spec and docs.

After 5 failed password attempts in a minute, password checks return `429` with
`Retry-After`; wait that many seconds. Tokens are not affected.

Revoke a token with `DELETE /api/v1/auth/tokens/{id}`. List them with `GET /api/v1/auth/tokens`.

## Find a meme

```sh
# Words and "quoted phrases" must all match: substrings of the title, tags, text in the
# image (OCR) and notes, case-insensitive. #tag filters by tag name.
curl -u :PASSWORD 'https://memes.example.com/api/v1/memes?q=too%20slow%20%23reaction'
# → {"items": [{"id": "m_…", "title": "…", "file_url": "/api/v1/memes/m_…/file", …}],
#    "next_cursor": null, "total": 1}
```

Other filters: `folder=<id>|root` (`&subfolders=true` to include subfolders), `tag=<id>`
(repeatable), `favorite=true`. Sort with `sort=relevance|newest|oldest|most_copied|title`.
Page with `limit` (≤ 200) and the returned `next_cursor`.

## Get the image

- `GET /api/v1/memes/{id}/file`: the stored image, byte for byte (PNG, JPEG or WebP).
- `GET /api/v1/memes/{id}/file?format=png`: converted to PNG.
- `GET /api/v1/memes/{id}/thumb?w=160|320|640`: a JPEG thumbnail (PNG if transparent).
- After handing a meme to a user, `POST /api/v1/memes/{id}/copied` counts it for
  `sort=most_copied`.

## Add memes

```sh
curl -u :PASSWORD -F file=@"this is fine.png" -F file=@other.jpg \
  -F folder_id=f_… https://memes.example.com/api/v1/memes
# → one result per file: {"status": "created" | "duplicate" | "rejected", "meme": {…}, "error": …}
```

The file name (without extension) becomes the title. Exact duplicates aren't stored twice:
you get `duplicate` and the existing meme. Images are stored unchanged.

## Organize

- `PATCH /api/v1/memes/{id}` with any of `title` (renames the file on disk), `folder_id`
  (moves it; `null` = library root), `tags` (replaces the set; tag ids), `ocr_text` (a
  manual correction, never overwritten by OCR), `notes`, `favorite`, `source_url`.
- `POST /api/v1/memes/bulk` with `{"ids": […], "action": "move", "folder_id": …}`, or
  `"tag"`/`"untag"` with `tag_ids`, `"favorite"` with `value`, or `"trash"`.
- Folders are real directories: `POST /api/v1/folders {"name", "parent_id"}`,
  `PATCH /api/v1/folders/{id}` (rename/move), `DELETE /api/v1/folders/{id}?recursive=true`.
- Tags: `GET/POST /api/v1/tags`, `PATCH`/`DELETE /api/v1/tags/{id}`. Names have no spaces.

## Delete and restore

`DELETE /api/v1/memes/{id}` moves a meme to the trash. `GET /api/v1/trash` lists the trash;
use `POST /api/v1/trash/{id}/restore`, `DELETE /api/v1/trash/{id}` (gone for good) or
`DELETE /api/v1/trash` (empty it). Trashed memes are deleted for good after
`trash_retention_days` (`GET/PATCH /api/v1/settings`, default 30).

## Changes made directly in the library folder

Files added, moved, renamed or deleted in `library/` on the server are picked up within
seconds (and on `POST /api/v1/library/rescan`). A moved file keeps its tags and text.

## Text in images (OCR)

Every new meme is queued for OCR (English). Its `ocr_state` tells you where it is:

| `ocr_state` | Meaning |
|---|---|
| `pending` | Queued or being read. Takes about a second per image, one image at a time. |
| `done` | `ocr_text` holds the recognized lines, joined with `\n` (may be empty). |
| `failed` | Couldn't be read; see the job's `error`. |
| `manual` | Corrected by hand (`PATCH … {"ocr_text": …}`). OCR never overwrites it. |

The text is searchable as soon as the job finishes. To wait for it:

```sh
# The meme's own state…
curl -u :PASSWORD https://memes.example.com/api/v1/memes/m_… | jq .ocr_state
# …or the queue: how much is left, and each job
curl -u :PASSWORD 'https://memes.example.com/api/v1/jobs?meme_id=m_…'
# → {"items": [{"id": "j_…", "kind": "ocr", "state": "queued|running|done|failed",
#    "error": null, …}], "queued": 3, "running": 1, "next_cursor": null}
```

Read an image again with `POST /api/v1/memes/{id}/ocr` (→ `202` and the job). Text that was
corrected by hand gets `409` unless you add `?force=true`. For many memes:
`POST /api/v1/memes/bulk {"ids": […], "action": "ocr"}` (skips hand-corrected text).
Finished jobs are kept for 7 days.

## Coming with later milestones

Captioning, SVG layers, rendering and templates (PLAN.md §8) will be documented here as
their endpoints land.
