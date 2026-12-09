-- The editor (PLAN.md §6). A document's content (canvas + layers) is JSON; every change is a
-- revision, and undo/redo move `revision` between 1 and `head`.

CREATE TABLE documents (
    id           TEXT PRIMARY KEY,
    title        TEXT NOT NULL DEFAULT '',
    -- The meme it was started from (if any).
    base_meme_id TEXT REFERENCES memes (id) ON DELETE SET NULL,
    -- The meme that saving produced; saving again updates that meme's file.
    meme_id      TEXT REFERENCES memes (id) ON DELETE SET NULL,
    -- The current revision, and the newest one (redo goes up to it).
    revision     INTEGER NOT NULL,
    head         INTEGER NOT NULL,
    content      TEXT NOT NULL,
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL
) STRICT;

CREATE UNIQUE INDEX documents_meme ON documents (meme_id) WHERE meme_id IS NOT NULL;
CREATE INDEX documents_updated ON documents (updated_at);

CREATE TABLE document_revisions (
    document_id TEXT NOT NULL REFERENCES documents (id) ON DELETE CASCADE,
    revision    INTEGER NOT NULL,
    content     TEXT NOT NULL,
    created_at  INTEGER NOT NULL,
    PRIMARY KEY (document_id, revision)
) STRICT;

-- Images used in documents that aren't memes (stickers, template parts). Files live in
-- .memeity/assets/<id>.<ext>.
CREATE TABLE assets (
    id         TEXT PRIMARY KEY,
    hash       TEXT NOT NULL UNIQUE,
    name       TEXT NOT NULL,
    mime       TEXT NOT NULL,
    width      INTEGER NOT NULL,
    height     INTEGER NOT NULL,
    size       INTEGER NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;
