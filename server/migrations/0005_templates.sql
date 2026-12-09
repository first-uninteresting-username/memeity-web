-- Templates (PLAN.md §6): layered documents with named slots, used to start new documents.
-- Content is the same JSON as a document's; templates have no history and are never
-- rasterized for storage (thumbnails render on request).

CREATE TABLE templates (
    id         TEXT PRIMARY KEY,
    name       TEXT NOT NULL,
    content    TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL
) STRICT;

-- The template a document was started from or last saved as.
ALTER TABLE documents ADD COLUMN template_id TEXT REFERENCES templates (id) ON DELETE SET NULL;
