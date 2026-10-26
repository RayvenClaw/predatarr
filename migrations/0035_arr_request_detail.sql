-- What each *arr request got (docs/specs/indexer-proxy.md §8.6): the request as the *arr sent it,
-- the indexers asked or skipped, and every release with what predatarr did to it. The request log
-- rows of its indexers (§8.5) point here. A ring: the janitor keeps the newest requests.
CREATE TABLE arr_request (
    id          INTEGER PRIMARY KEY,
    at          INTEGER NOT NULL,
    instance_id INTEGER NOT NULL REFERENCES instance(id) ON DELETE CASCADE,
    -- The entry the *arr asked: `torrent` or `usenet` (the combined entries, §5.6), or an indexer id.
    entry       TEXT    NOT NULL,
    kind        TEXT    NOT NULL CHECK (kind IN ('caps', 'rss', 'search')),
    -- The canonical request as the *arr sent it (spec §7.1); never a key.
    query       TEXT    NOT NULL,
    ms          INTEGER NOT NULL,
    -- Why nothing was asked, when nothing was: `later_page` (a search comes whole on its first page).
    note        TEXT,
    received    INTEGER NOT NULL DEFAULT 0,
    sent        INTEGER NOT NULL DEFAULT 0,
    filtered    INTEGER NOT NULL DEFAULT 0,
    renamed     INTEGER NOT NULL DEFAULT 0,
    dropped     INTEGER NOT NULL DEFAULT 0,
    -- Indexers behind the entry that were not asked: [{"indexer_id": 3, "reason": "rss_off"}, …].
    skipped     TEXT    NOT NULL DEFAULT '[]',
    -- More releases came back than are kept per request; the counts above cover all of them.
    truncated   INTEGER NOT NULL DEFAULT 0
) STRICT;
CREATE INDEX arr_request_instance ON arr_request(instance_id, id);
CREATE INDEX arr_request_at ON arr_request(at);

ALTER TABLE indexer_request ADD COLUMN arr_request_id INTEGER REFERENCES arr_request(id) ON DELETE SET NULL;
CREATE INDEX indexer_request_arr ON indexer_request(arr_request_id) WHERE arr_request_id IS NOT NULL;

-- One row per release an indexer brought for an *arr request, in the order they came.
CREATE TABLE arr_request_release (
    request_id      INTEGER NOT NULL REFERENCES arr_request(id) ON DELETE CASCADE,
    pos             INTEGER NOT NULL,
    indexer_id      INTEGER NOT NULL,
    -- The title as the indexer named it; `sent_title` when predatarr renamed it for the *arr,
    -- `would_title` when the instance only logs what it would rename.
    title           TEXT    NOT NULL,
    sent_title      TEXT,
    would_title     TEXT,
    -- The title fits several library items, so it was left alone.
    title_ambiguous INTEGER NOT NULL DEFAULT 0,
    size            INTEGER NOT NULL,
    seeders         INTEGER,
    -- `sent`, or why not: `filtered` (the release filter), `min_seeders` (the link's minimum),
    -- `no_link` (no download link could be made).
    decision        TEXT    NOT NULL CHECK (decision IN ('sent', 'filtered', 'min_seeders', 'no_link')),
    -- The filter rule and the quality profile behind it, for `filtered` and for the notes.
    rule            TEXT,
    profile_id      INTEGER,
    -- On a sent release: `would_filter` (log mode), `kept_guard` (the RSS guard kept it),
    -- `unsure` (a rule could not be decided), `filter_failed` (the filter could not judge the page).
    note            TEXT,
    PRIMARY KEY (request_id, pos)
) STRICT, WITHOUT ROWID;
