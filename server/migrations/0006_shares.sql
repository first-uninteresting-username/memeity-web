-- Public read-only share links (PLAN.md §2). Every link expires; expired links answer 410 until
-- they are cleaned up 30 days later. Purging a meme deletes its links.

CREATE TABLE shares (
    token      TEXT PRIMARY KEY,
    meme_id    TEXT NOT NULL REFERENCES memes (id) ON DELETE CASCADE,
    created_at INTEGER NOT NULL,
    expires_at INTEGER NOT NULL
) STRICT;

CREATE INDEX shares_meme ON shares (meme_id);
CREATE INDEX shares_expires ON shares (expires_at);
