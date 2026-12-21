-- Release pictures are re-encoded as AVIF (docs/specs/indexer-proxy.md §8.8). `checked` marks the
-- ones that went through it; the rest, stored before, are done once in the background.
ALTER TABLE search_image ADD COLUMN checked INTEGER NOT NULL DEFAULT 0;
CREATE INDEX search_image_unchecked ON search_image (id) WHERE checked = 0;
