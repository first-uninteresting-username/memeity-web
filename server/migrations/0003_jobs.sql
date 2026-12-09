-- Background jobs (PLAN.md §8 M3). For now only `ocr`: read the text in one meme's image.
-- The worker in server/src/jobs.rs runs queued jobs one at a time, oldest first.

CREATE TABLE jobs (
    id          TEXT PRIMARY KEY,
    kind        TEXT NOT NULL CHECK (kind IN ('ocr')),
    meme_id     TEXT REFERENCES memes (id) ON DELETE CASCADE,
    -- queued → running → done | failed. A job left `running` by a crash is queued again
    -- at startup.
    state       TEXT NOT NULL DEFAULT 'queued' CHECK (state IN ('queued', 'running', 'done', 'failed')),
    error       TEXT,
    created_at  INTEGER NOT NULL,
    started_at  INTEGER,
    finished_at INTEGER
) STRICT;

CREATE INDEX jobs_state ON jobs (state, created_at);
CREATE INDEX jobs_meme ON jobs (meme_id);
