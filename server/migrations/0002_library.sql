-- The library (PLAN.md §4). Folders mirror directories under library/; a meme's file is
-- library/<folder path>/<file_name>. All changes go through server/src/library.

CREATE TABLE folders (
    id         TEXT PRIMARY KEY,
    -- Relative to library/, '/'-separated, no leading or trailing slash. Unique.
    path       TEXT NOT NULL UNIQUE,
    created_at INTEGER NOT NULL
) STRICT;

CREATE TABLE memes (
    id           TEXT PRIMARY KEY,
    -- SHA-256 of the file. Stable identity: a file moved outside the app keeps its meme.
    hash         TEXT NOT NULL UNIQUE,
    title        TEXT NOT NULL,
    folder_id    TEXT REFERENCES folders (id),
    -- File name inside the folder: sanitized title + collision suffix + extension.
    file_name    TEXT NOT NULL,
    mime         TEXT NOT NULL,
    width        INTEGER NOT NULL,
    height       INTEGER NOT NULL,
    size         INTEGER NOT NULL,
    -- Last seen on disk; a rescan re-hashes only when these change.
    mtime        INTEGER NOT NULL,
    ocr_text     TEXT NOT NULL DEFAULT '',
    -- pending | done | failed | manual (manual corrections win over re-OCR)
    ocr_state    TEXT NOT NULL DEFAULT 'pending',
    notes        TEXT NOT NULL DEFAULT '',
    source_url   TEXT,
    favorite     INTEGER NOT NULL DEFAULT 0,
    times_copied INTEGER NOT NULL DEFAULT 0,
    created_at   INTEGER NOT NULL,
    updated_at   INTEGER NOT NULL,
    -- Set while in the trash. trash_file is the file under .memeity/trash/, NULL when the
    -- file was deleted outside the app (then the meme can't be restored until it reappears).
    trashed_at   INTEGER,
    trash_file   TEXT
) STRICT;

-- Live memes can't share a path.
CREATE UNIQUE INDEX memes_path ON memes (ifnull(folder_id, ''), file_name) WHERE trashed_at IS NULL;
CREATE INDEX memes_folder ON memes (folder_id);
CREATE INDEX memes_trashed ON memes (trashed_at);

CREATE TABLE tags (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL UNIQUE COLLATE NOCASE,
    color      TEXT NOT NULL,
    created_at INTEGER NOT NULL
) STRICT;

CREATE TABLE meme_tags (
    meme_id TEXT NOT NULL REFERENCES memes (id) ON DELETE CASCADE,
    tag_id  TEXT NOT NULL REFERENCES tags (id) ON DELETE CASCADE,
    PRIMARY KEY (meme_id, tag_id)
) STRICT;

-- Search index, maintained by the server (search::reindex). The trigram tokenizer matches
-- substrings, so "people" finds OCR output like "Peoplewith" (docs/spikes.md).
CREATE VIRTUAL TABLE memes_fts USING fts5 (
    meme_id UNINDEXED,
    title,
    tags,
    ocr_text,
    notes,
    tokenize = 'trigram'
);
