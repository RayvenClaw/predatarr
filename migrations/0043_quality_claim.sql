-- What a downloaded release's name claimed about its quality, against what the *arr then read
-- from the file (docs/specs/queue-automation.md §10). Recorded for every file of a finished
-- download predatarr lists, agreeing or not, so the share of names that over-claim can be told
-- per marker, group and indexer. Evidence for a later release-filter rule; nothing filters on it.
CREATE TABLE quality_claim (
    id                 INTEGER PRIMARY KEY,
    instance_id        INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    download_id        TEXT    NOT NULL,
    -- The file's name in the download, without its directory.
    file_name          TEXT    NOT NULL,
    -- The release the *arr grabbed (its queue title).
    release_title      TEXT    NOT NULL,
    indexer            TEXT,
    protocol           TEXT,
    release_group      TEXT,
    item_kind          TEXT    NOT NULL CHECK (item_kind IN ('movie', 'episode')),
    -- The *arr's movie or episode id, if the file was matched to one.
    arr_item_id        INTEGER,
    -- The *arr's parse of the release name when it grabbed it.
    claimed_quality    TEXT    NOT NULL,
    claimed_source     TEXT    NOT NULL,
    claimed_resolution INTEGER NOT NULL,
    -- predatarr's own release-filter parse of the release title; NULL where it is not sure.
    parsed_quality     TEXT,
    -- The *arr's reading of the downloaded file (its media info).
    file_quality       TEXT    NOT NULL,
    file_source        TEXT    NOT NULL,
    file_resolution    INTEGER NOT NULL,
    -- agrees, lower (the file is below the claimed resolution), higher, or differs (same
    -- resolution, another quality).
    verdict            TEXT    NOT NULL CHECK (verdict IN ('agrees', 'lower', 'higher', 'differs')),
    -- The *arr's reasons for not importing the file, as it gave them.
    rejections_json    TEXT    NOT NULL DEFAULT '[]',
    -- not_upgrade, matched_by_id, other: what the queue said held the download back.
    arr_block          TEXT,
    first_seen_at      INTEGER NOT NULL,
    last_seen_at       INTEGER NOT NULL,
    seen_count         INTEGER NOT NULL DEFAULT 1,
    UNIQUE (instance_id, download_id, file_name)
) STRICT;
CREATE INDEX quality_claim_seen ON quality_claim(last_seen_at);
CREATE INDEX quality_claim_instance ON quality_claim(instance_id, verdict, last_seen_at);
