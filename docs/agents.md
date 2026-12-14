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
(repeatable), `favorite=true`. Sort with `sort=relevance|newest|oldest|most_copied|title|random`.
Page with `limit` (≤ 200) and the returned `next_cursor`. `sort=random` shuffles; its
`next_cursor` keeps the same shuffle, and `seed=<number>` picks a repeatable one.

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

## Add memes from a link

```sh
curl -u :PASSWORD -X POST https://memes.example.com/api/v1/memes/import \
  -H 'content-type: application/json' -d '{"url": "https://x.com/someone/status/1349…"}'
# → one result per picture, like uploads: [{"status": "created", "meme": {…}, …}]
```

Works for posts on X, Reddit and Bluesky (every picture in the post) and Imgur image links.
Pictures are saved at full size, titled after the post's text, with `source_url` set to the
link; `folder_id` is optional. A link to one photo of a tweet (`…/photo/2`) saves just that
one. Videos and GIFs can't be saved (`422`). Other sites and Imgur albums are a `400`. When
the site can't be reached or refuses (Reddit blocks many servers), it's a `502`: download
the picture and upload it instead.

## Organize

- `PATCH /api/v1/memes/{id}` with any of `title` (renames the file on disk), `folder_id`
  (moves it; `null` = library root), `tags` (replaces the set; tag ids), `ocr_text` (a
  manual correction, never overwritten by OCR), `notes`, `favorite`, `source_url`.
- `POST /api/v1/memes/bulk` with `{"ids": […], "action": "move", "folder_id": …}`, or
  `"tag"`/`"untag"` with `tag_ids`, `"favorite"` with `value`, or `"trash"`.
- Folders are real directories: `POST /api/v1/folders {"name", "parent_id"}`,
  `PATCH /api/v1/folders/{id}` (rename/move), `DELETE /api/v1/folders/{id}?recursive=true`.
- Tags: `GET/POST /api/v1/tags`, `PATCH`/`DELETE /api/v1/tags/{id}`. Names have no spaces.

## Share a link

```sh
curl -u :PASSWORD -X POST https://memes.example.com/api/v1/memes/m_…/share \
  -H 'content-type: application/json' -d '{"expires_in": 86400}'
# → {"token": "…", "url": "https://memes.example.com/s/…", "expires_at": …, "expired": false}
```

The `url` serves the image to anyone, without credentials, until it expires (`expires_in`:
60 seconds to a year, default 7 days). Then it answers `410`. `GET /api/v1/shares` lists links
(`?meme_id=`, `?expired=true`). `DELETE /api/v1/shares/{token}` revokes one at once. A meme in
the trash isn't served. `url` is absolute only when the server knows its public address
(`MEMEITY_PUBLIC_URL`); otherwise it's a path on this server. Copying the image is usually
better than sharing a link.

## Delete and restore

`DELETE /api/v1/memes/{id}` moves a meme to the trash. `GET /api/v1/trash` lists the trash;
use `POST /api/v1/trash/{id}/restore`, `DELETE /api/v1/trash/{id}` (gone for good) or
`DELETE /api/v1/trash` (empty it). Trashed memes are deleted for good after
`trash_retention_days` (`GET/PATCH /api/v1/settings`, default 30).

## Export and import

```sh
curl -u :PASSWORD -o memeity.zip https://memes.example.com/api/v1/export
curl -u :PASSWORD -F file=@memeity.zip https://other.example.com/api/v1/import
# → {"memes_created": 412, "memes_existing": 3, "folders_created": 9, "tags_created": 14,
#    "assets": 5, "templates": 2, "documents": 30, "errors": []}
```

The export is one zip: `memeity.json` (metadata), `library/…` (every meme not in the trash,
byte for byte, in its folders) and `assets/…`. It holds tags, text from images, notes,
favorites, copy counts, editor documents (their current state, not their history) and
templates. Share links, API tokens and settings aren't exported.

Import merges: folders are matched by path and tags by name. An image the library already has
keeps its own details and only gains the export's tags. Text that was already read isn't read
again. Importing the same export twice adds no memes, but does add its documents and
templates again. Items that can't be imported are listed in `errors`; the rest still
imports. The request finishes when the import does.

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

## Edit a meme (layers)

Edits happen in a **document**: a canvas plus layers, bottom to top. The server compiles it
to SVG and renders it with the same fonts the web editor previews with. Originals are never
changed: saving writes a new meme (and later saves update that one).

```sh
B=https://memes.example.com/api/v1
# 1. Start from a meme (it becomes the locked bottom layer "base"), or from an empty canvas:
curl -u :PASSWORD -X POST $B/documents -H 'content-type: application/json' \
  -d '{"base_meme_id": "m_…"}'                 # or {"width": 1080, "height": 1080}
# → {"id": "d_…", "revision": 1, "canvas": {…}, "layers": [{"id": "base", …}], …}

# 2. Add a caption. Text spans the canvas near the top unless you give a transform.
curl -u :PASSWORD -X POST $B/documents/d_…/layers -H 'content-type: application/json' \
  -d '{"type": "text", "text": "When the API works on the first try"}'
# → {"layer": {"id": "l_…", "transform": {…}}, "document": {…}}

# 3. Look at it (PNG), adjust, look again.
curl -u :PASSWORD "$B/documents/d_…/render?scale=0.5" -o preview.png
curl -u :PASSWORD -X PATCH $B/documents/d_…/layers/l_… -H 'content-type: application/json' \
  -d '{"size": 110, "transform": {"y": 900}}'

# 4. Save into the library (lossless WebP). The response has the new meme.
curl -u :PASSWORD -X POST $B/documents/d_…/save
```

**Layers** (`POST /documents/{id}/layers`, `?index=` to insert below the top). Every layer is a
box, `transform: {x, y, width, height, rotation}` in canvas pixels; content is drawn inside it
and rotates around its center. Common fields: `name`, `visible`, `locked`, `opacity` (0–1), `slot` (templates, below).

| `type` | Fields | Notes |
|---|---|---|
| `text` | `text`, `size`, `fill`, `stroke` (outline color or `null`), `stroke_width` (× size, default 0.08), `align`, `line_height`, `uppercase` (default true) | Wraps to the box width; the server sets the height. Font: Anton, emoji via Noto Emoji. |
| `image` | `source: {"meme": id}` or `{"asset": id}` | Stretched to the box; a new one fits the canvas. Upload stickers with `POST /assets` (multipart `file`). |
| `shape` | `shape`: `rect`, `ellipse`, `line`, `arrow`; `fill`, `stroke`, `stroke_width`, `corner_radius` | Lines and arrows run left → right through the box; rotate the layer to aim them. |
| `drawing` | `strokes: [{points: [[x,y]…], color, width}]`, `erase: [{points, width}]`, `view: [w, h]` | Points are in `view` space (default: the box size). Erase strokes only cut this layer. |
| `svg` | `markup`: one `<svg>` element with a `viewBox` | Sanitized: no scripts, styles, event handlers, foreignObject or outside links. |

**Change a layer** with `PATCH /documents/{id}/layers/{layer_id}`: a JSON merge patch, so send
only what changes (`{"transform": {"rotation": -10}}` keeps x/y/width/height). Arrays such as
`strokes` are replaced as a whole. `null` resets a field to its default. Other layer calls:
`DELETE …/layers/{layer_id}`, `POST …/layers/{layer_id}/move {"index": 0}` (0 = bottom).

**Canvas**: `PATCH /documents/{id}/canvas` with any of `background` (`null` = transparent),
`rotation` (0/90/180/270), `width`/`height`, and `extend: {top, right, bottom, left}` which
grows the canvas (a caption bar: `{"extend": {"top": 250}, "background": "#fff"}`) or crops it
with negative values; layers keep their place on the picture.

**History**: every change is a revision. `POST …/undo`, `POST …/redo`, `GET …/revisions`.
Send `If-Match: <revision>` on changes to make sure nobody edited in between: a stale one gets
`409`, so re-read the document and retry. Without `If-Match` the change applies to whatever is
current.

**Output**: `GET …/svg` (the compiled SVG), `GET …/render?format=png|webp|jpeg&scale=0.05–4`,
and `POST /render` with `{"canvas": …, "layers": […], "format": "png"}` to render something
without storing a document. `POST …/save` takes optional `title`, `folder_id` and
`as_new: true` (another meme instead of updating the one this document saved before). Memes
made in the editor have `document_id`: open that document to keep editing.

## Start from a template

A template is a document with **slots**: image and text layers with a `slot` name. Filling it
makes a new document in one call.

```sh
B=https://memes.example.com/api/v1
# 1. Pick a template and read its slots.
curl -u :PASSWORD $B/templates
# → [{"id": "tpl_…", "name": "Top and bottom", "width": 1080, "height": 1080,
#     "slots": [{"name": "image", "type": "image", "layer_id": "l_…", "text": null},
#               {"name": "top", "type": "text", "layer_id": "l_…", "text": "TOP TEXT"}],
#     "thumb_url": "/api/v1/templates/tpl_…/thumb"}]

# 2. Fill it: text slots take a string, image slots a meme id (or an asset id, or
#    {"meme": id} / {"asset": id}). Slots you leave out keep the template's text or stay empty.
curl -u :PASSWORD -X POST $B/documents -H 'content-type: application/json' \
  -d '{"template_id": "tpl_…", "fill": {"top": "when the tests pass", "image": "m_…"}}'
# → a normal document (see "Edit a meme"): look at it, adjust, then save it.
curl -u :PASSWORD -X POST $B/documents/d_…/save
```

- A picture is fitted into its slot's box with its aspect ratio kept (centered, not cropped).
- A misspelled slot is a `400` that lists the template's slots.
- An empty image slot renders as a grey placeholder. Saving the document is refused (`409`)
  until you fill it: `PATCH …/layers/{layer_id} {"source": {"meme": "m_…"}}` (fitted into the
  slot's box the same way), or hide or delete the layer.
- `GET /templates/{id}/thumb?w=160|320|640` is a WebP preview.

**Make a template**: build a document, mark layers as slots with
`PATCH …/layers/{layer_id} {"slot": "top"}` (image and text layers; letters, digits, `-`, `_`;
unique), then `POST /documents/{id}/save-as-template {"name": "…"}`. Add `"template_id"` to
replace that template's layers instead (`200`; new templates get `201`). Or send content
directly: `POST /templates {"name", "canvas", "layers"}`. When a template is stored, image
slots are emptied and pictures from the library are copied into assets, so the template
doesn't break if the meme is deleted. Manage them with `GET`/`PATCH`/`DELETE
/templates/{id}` (`PATCH` takes `name`, `canvas`, `layers`). An asset used by a template can't be
deleted (`409`).

## MCP

`/mcp` is a [Model Context Protocol](https://modelcontextprotocol.io) server (Streamable HTTP,
stateless) with the same credentials as the REST API: a Bearer token is best. For example,
in an MCP client config:

```json
{ "url": "https://memes.example.com/mcp", "headers": { "Authorization": "Bearer memeity_…" } }
```

Each tool calls the REST API above, so it behaves and fails the same way; a failed call is a
tool error whose text is the status and the problem `detail`.

| Tool | REST |
|---|---|
| `search_memes` (`query`, `folder_id`, `tag_id`, `favorite`, `sort`, `limit`, `cursor`) | `GET /memes` |
| `get_meme` (details plus a 640 px preview image), `update_meme` (`changes`) | `GET`/`PATCH /memes/{id}` |
| `share_meme` (`expires_in` seconds) | `POST /memes/{id}/share` |
| `import_from_link` (`url`, `folder_id`) | `POST /memes/import` |
| `list_folders`, `list_tags`, `list_templates` | `GET /folders`, `/tags`, `/templates` |
| `create_document` (`base_meme_id`, or `template_id` + `fill`, or `width`/`height`) | `POST /documents` |
| `get_document`, `add_layer`, `update_layer` (merge patch), `delete_layer`, `move_layer`, `update_canvas`, `undo`, `redo` | the editor endpoints |
| `render_document` (a PNG image; by default the longer side is at most 1024 px) | `GET /documents/{id}/render` |
| `save_document`, `save_as_template` | `POST /documents/{id}/save`, `…/save-as-template` |

Uploading, trash, folders and tags management, and settings are REST only.

This guide is also served as `/llms.txt`.

